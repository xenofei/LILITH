//! The watch loop (module docs of [`super`]): which folder to watch, the seed and catch-up
//! scans, the stability wait, and taking a new file into the inbox.

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lil_parse::{MetaError, PngTextError, PngTextLimits, comfy_meta, read_text_chunk_from};
use lil_platform::output_watch::{
    OutputFile, OutputWatch, Source, being_written, open_source, output_identity, same_file,
    scan_output,
};
use lil_platform::watcher::DirChange;
use lil_schema::media_kind_of;
use lil_schema::time::rfc3339;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::entry::{self, EntryState, InboxEntry, InboxMetadata, Known, MetadataState, Refusal};
use super::seen::{self, SEEDED, SeenRow};
use super::{INBOX_TOPIC, Inbox, MAX_FILE, RESCAN, WatchState};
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
/// The thumbnail tier rendered for a new entry.
const THUMB_PX: u32 = 256;
/// The text chunk whose ComfyUI graph the metadata comes from.
const PROMPT_CHUNK: &str = "prompt";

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

/// The last component of an output-relative path.
fn name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Every file under `folder` (none when it can't be listed: it doesn't exist yet, say). A file
/// is opened for its file id only when it may be new: its key isn't in `seen`, or its listed
/// size or last write differs from its row (the suite's own outputs never are).
async fn scan(folder: &Path, seen: Arc<HashMap<String, SeenRow>>) -> Vec<OutputFile> {
    let folder = folder.to_path_buf();
    tokio::task::spawn_blocking(move || {
        scan_output(&folder, |f| {
            !suite_output(name_of(&f.rel))
                && seen.get(&f.rel).is_none_or(|row| row.differs(&f.identity))
        })
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default()
}

impl Watching {
    /// The seed or catch-up scan (module docs of [`super`]).
    async fn start(open: Arc<OpenWorkspace>, folder: PathBuf) -> Result<Watching, String> {
        let seen = Arc::new(seen::load(&open.state).await.map_err(|e| e.to_string())?);
        let (watch, changes) = match OutputWatch::start(&folder) {
            Ok((watch, rx)) => (Some(watch), Some(rx)),
            Err(e) => {
                tracing::debug!(folder = %folder.display(), error = %e, "no folder watch yet; the rescans look");
                (None, None)
            }
        };
        // A folder a failed or interrupted copy left goes to the trash; its file isn't seen,
        // so this scan takes it again.
        let (known, unfinished) = entry::existing(&open.store).await;
        for import_id in &unfinished {
            entry::discard_folder(&open.store, import_id).await;
        }
        let files = scan(&folder, seen.clone()).await;
        let mut w = Watching {
            open,
            folder,
            watch,
            changes,
            seen,
            pending: HashMap::new(),
            known,
            last_scan: Instant::now(),
            dirty: false,
        };
        if w.seen.contains_key(SEEDED) {
            let refresh = w.consider(files);
            w.remember(refresh).await;
        } else {
            // The first run: everything already there is seen, nothing is inboxed.
            let rows: Vec<SeenRow> = files
                .iter()
                .filter(|f| !suite_output(name_of(&f.rel)))
                .map(SeenRow::of)
                .chain([SeenRow::seeded()])
                .collect();
            seen::upsert(&w.open.state, rows.clone())
                .await
                .map_err(|e| e.to_string())?;
            let map = Arc::make_mut(&mut w.seen);
            map.extend(rows.into_iter().map(|r| (r.key.clone(), r)));
        }
        Ok(w)
    }

    /// Adds the new files of a scan to the pending ones (module docs of [`super`]): a pending
    /// file the scan no longer lists is dropped, and one listed with another identity waits
    /// again. Returns the rows of seen files that are the same files with another size or last
    /// write, to be written so they aren't opened again.
    fn consider(&mut self, files: Vec<OutputFile>) -> Vec<SeenRow> {
        let now = Instant::now();
        let listed: HashSet<&str> = files.iter().map(|f| f.rel.as_str()).collect();
        self.pending.retain(|rel, _| listed.contains(rel.as_str()));
        let mut refresh = Vec::new();
        for file in files {
            if suite_output(name_of(&file.rel)) {
                continue;
            }
            if let Some(row) = self.seen.get(&file.rel) {
                // Listed as it was: not opened, not new.
                if !file.opened || !row.is_new(&file.identity) {
                    if file.opened && row.differs(&file.identity) {
                        refresh.push(SeenRow::of(&file));
                    }
                    continue;
                }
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
        refresh
    }

    /// Writes `rows` to `inbox_seen` and the map (a failure is logged: the file may be taken
    /// again).
    async fn remember(&mut self, rows: Vec<SeenRow>) {
        if rows.is_empty() {
            return;
        }
        if let Err(e) = seen::upsert(&self.open.state, rows.clone()).await {
            tracing::warn!(error = %e, "the inbox_seen rows can't be written");
        }
        let map = Arc::make_mut(&mut self.seen);
        map.extend(rows.into_iter().map(|r| (r.key.clone(), r)));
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

    /// A rescan when one is due or [`RESCAN`] has passed, then every pending file whose wait is
    /// over.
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
            let files = scan(&self.folder, self.seen.clone()).await;
            let refresh = self.consider(files);
            self.remember(refresh).await;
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
                Err(Retry::Gone) => self.dirty = true,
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
        // The bytes, read only through a checked handle (the copy, module docs of [`super`]),
        // which the staging then copies from.
        let mut sha256 = None;
        let mut source = None;
        if refused.is_none() {
            if let Err(e) = store.failpoints().hit("inbox.before_copy") {
                return Err(Retry::Failed(format!("fail point inbox.before_copy: {e}")));
            }
            match checked_hash(&self.folder, file).await? {
                Some((hash, handle)) => {
                    sha256 = Some(hash);
                    source = Some(handle);
                }
                None => refused = Some(Refusal::Link),
            }
        }
        // An entry already written for these bytes there (a crash before its seen row): only
        // the row.
        let this = Known {
            size: file.identity.size,
            sha256: sha256.clone(),
            refused,
        };
        if self
            .known
            .get(&path_key(&original))
            .is_some_and(|k| k.contains(&this))
        {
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
            match copy(&store, &self.folder, checked, &name, &rel, &import_id).await {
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
        if let Err(e) = entry::write_new(&store, &entry).await {
            if folder_exists(&store, &import_id).await {
                entry::discard_folder(&store, &import_id).await;
            }
            return Err(Retry::Failed(format!("inbox.json: {e}")));
        }
        self.known
            .entry(path_key(&original))
            .or_default()
            .push(Known::of(&entry));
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
    /// It changed while it was read: it waits again.
    Changed,
    Failed(String),
}

/// Why a copy was given up.
enum CopyFail {
    /// The source was refused at its check after the staging ([`Source::Refused`], module docs
    /// of [`super`]): nothing was copied, and it is listed as refused `link`.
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

/// The SHA-256 of `file` read through a handle [`open_source`] opened (inside `folder`, the
/// file the scan saw), and that handle; `None` when the check refuses it ([`Source::Refused`]),
/// [`Retry::Gone`] when the file is gone or another file is there ([`Source::Gone`]).
async fn checked_hash(
    folder: &Path,
    file: &OutputFile,
) -> Result<Option<(String, std::fs::File)>, Retry> {
    let (folder, source) = (folder.to_path_buf(), file.clone());
    type Read = Option<(String, u64, std::fs::File)>;
    let read = tokio::task::spawn_blocking(move || -> std::io::Result<Result<Read, Retry>> {
        let mut handle = match open_source(&folder, &source)? {
            Source::Opened(handle) => handle,
            Source::Refused => return Ok(Ok(None)),
            Source::Gone => return Ok(Err(Retry::Gone)),
        };
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut size = 0u64;
        loop {
            let n = handle.read(&mut buf)?;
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
/// there reaches the staging), and a commit (as [`Writer::Other`]); after the staging the
/// source must pass [`still_the_source`]. A failure after the commit moves the folder to the
/// trash.
async fn copy(
    store: &Store,
    folder: &Path,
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
        .stage_from_file(&handle, source, name, Writer::Other)
        .await;
    let (staged, staged_sha) = match staged {
        Ok(staged) => staged,
        Err(e) => {
            let _ = store.release_handle(handle).await;
            return Err(failed(e));
        }
    };
    let checks = match store.failpoints().hit("inbox.after_stage") {
        Err(e) => Err(CopyFail::Retry(Retry::Failed(format!(
            "fail point inbox.after_stage: {e}"
        )))),
        Ok(()) => still_the_source(folder, file, sha256, &staged_sha).await,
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
/// still the file the scan saw inside `folder`, and the staged copy holds the bytes the first
/// checked handle hashed to `sha256`.
async fn still_the_source(
    folder: &Path,
    file: &OutputFile,
    sha256: &str,
    staged_sha: &str,
) -> Result<(), CopyFail> {
    let (folder, source) = (folder.to_path_buf(), file.clone());
    let check = tokio::task::spawn_blocking(move || open_source(&folder, &source)).await;
    match check {
        Ok(Ok(Source::Opened(_))) => {}
        Ok(Ok(Source::Refused)) => return Err(CopyFail::Link),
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
}
