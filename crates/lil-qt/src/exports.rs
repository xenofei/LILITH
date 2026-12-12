//! The exported copies behind Copy's and a drag's file URL (APP-068, APP-070; P4c-R19, P4c-R35;
//! Appendix J "Clipboard and drag-out"). These "exports" are copies of a sealed version's primary
//! file in the app's exports folder, not the CSV and bundle writes that `wait_for_exports` waits
//! for at quit.
//!
//! - **The source** ([`source_path`]): `<workspace root>\projects\<project>\assets\<asset_id>\<path>`
//!   by [`crate::asset_detail::workspace_path`]'s rule, each part checked on its text first.
//!   [`check_source`] looks at it by its attributes alone, never opening it: a cloud placeholder,
//!   a link or another reparse point, and a missing file are refused ([`WhyNot`]).
//! - **What each kind offers** ([`offers`], P4c-R35) and **the ref payload** ([`ref_payload`],
//!   ARCH-043: `{"refs":[{"ref","type","version","thumb"?}]}`).
//! - **The cache** (`<exports>\<sha256>\<name>`, [`export_path`]): [`materialize`] copies the
//!   source in through a temporary name, never read-only and never under the workspace;
//!   [`evict`] removes the entries whose folder is older than 7 days, sparing those in use.
//!   One lock covers both, and every path `materialize` hands out in this run stays in use for
//!   the rest of the run.
//! - **Prepared files** ([`prepare`], [`export_file`]): the bridge prepares a Copy or a drag off
//!   the GUI thread and gets a token; the shim's lazy file URL asks [`export_file`] by that token
//!   when a program wants the file, and the copy is made then (at once for a file over 64 MiB,
//!   [`eager`]).
//!
//! Log lines name no path, file name or hash: `export_made {ms, bytes, reused}` and
//! `export_failed {why}`.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde_json::{Value, json};

/// An entry whose folder is older than this is removed at app start.
pub const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// A primary file over this many bytes is copied at once, off the GUI thread ([`eager`]).
pub const EAGER_BYTES: u64 = 64 * 1024 * 1024;
/// The most a `text/uri-list` read at start may hold.
pub const MAX_URI_LIST: usize = 1024 * 1024;
/// The temporary copies' suffix (`.<name>.<n>.lil-tmp` in the entry's folder).
const TMP_SUFFIX: &str = ".lil-tmp";

/// Why a Copy or a drag isn't made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyNot {
    Take,
    Unsealed,
    Several,
    Cloud,
    Missing,
    Changed,
    NoHash,
    NoPrimary,
    NoFolder,
}

impl WhyNot {
    pub const ALL: [WhyNot; 9] = [
        WhyNot::Take,
        WhyNot::Unsealed,
        WhyNot::Several,
        WhyNot::Cloud,
        WhyNot::Missing,
        WhyNot::Changed,
        WhyNot::NoHash,
        WhyNot::NoPrimary,
        WhyNot::NoFolder,
    ];

    /// The code QML names it by.
    pub fn code(self) -> &'static str {
        match self {
            WhyNot::Take => "take",
            WhyNot::Unsealed => "unsealed",
            WhyNot::Several => "several",
            WhyNot::Cloud => "cloud",
            WhyNot::Missing => "missing",
            WhyNot::Changed => "changed",
            WhyNot::NoHash => "no_hash",
            WhyNot::NoPrimary => "no_primary",
            WhyNot::NoFolder => "no_folder",
        }
    }

    pub fn from_code(code: &str) -> Option<WhyNot> {
        WhyNot::ALL.into_iter().find(|w| w.code() == code)
    }
}

/// The words for `reason`: the only ones the app shows for it.
pub fn why_not(reason: WhyNot) -> &'static str {
    match reason {
        WhyNot::Take => "A take can't be copied. Sign it off first.",
        WhyNot::Unsealed => "Nothing is signed off yet.",
        WhyNot::Several => "Copy works on one asset at a time.",
        WhyNot::Cloud => "This file is in the cloud only. Make it available offline to copy it.",
        WhyNot::Missing => "This file is missing from the workspace.",
        WhyNot::Changed => "This file isn't the one that was signed off, so it isn't copied.",
        WhyNot::NoHash => "This file's hash isn't recorded, so it isn't copied.",
        WhyNot::NoPrimary => "This version has no file to copy.",
        WhyNot::NoFolder => "Copy isn't available in this run.",
    }
}

/// The formats a file offers (P4c-R35).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offers {
    /// `application/x-lilith-ref`.
    pub ref_json: bool,
    /// The exact bytes as the Windows "PNG" format.
    pub png: bool,
    /// A bitmap (the thumbnail service's 4096 render).
    pub bitmap: bool,
    /// The file URL of an exported copy.
    pub url: bool,
}

/// What a file of `media_kind` named `name` offers: the exact PNG bytes for an image named
/// `.png`, a bitmap for an image the thumbnail service renders, the ref and the file URL always.
pub fn offers(media_kind: &str, name: &str) -> Offers {
    let image = media_kind == "image";
    Offers {
        ref_json: true,
        png: image && name.to_ascii_lowercase().ends_with(".png"),
        bitmap: image && lil_schema::display::renderable(name),
        url: true,
    }
}

/// One ref of the payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefItem {
    /// The sealed version's ref, as `asset.get_version` gives it.
    pub r#ref: String,
    /// The asset's type.
    pub kind: String,
    pub version: String,
    /// The workspace-relative path of the file that shows the asset (`display.path`).
    pub thumb: Option<String>,
}

/// `application/x-lilith-ref`'s bytes: UTF-8 JSON `{"refs":[{"ref","type","version","thumb"?}]}`.
/// A `thumb` that is empty or not workspace-relative is left out.
pub fn ref_payload(refs: &[RefItem]) -> Vec<u8> {
    let refs: Vec<Value> = refs
        .iter()
        .map(|r| {
            let mut item = json!({"ref": r.r#ref, "type": r.kind, "version": r.version});
            if let Some(thumb) = r.thumb.as_deref().filter(|t| workspace_relative(t)) {
                item["thumb"] = Value::from(thumb);
            }
            item
        })
        .collect();
    json!({ "refs": refs }).to_string().into_bytes()
}

/// One plain part of a path: not empty, not ending in `.` or a space (so not `.` or `..`), and
/// none of `<>:"/\|?*` or a control character.
pub fn plain_part(part: &str) -> bool {
    !part.is_empty()
        && !part.ends_with(['.', ' '])
        && !part.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
}

/// The sealed file's place: `<root>\projects\<project>\assets\<asset_id>\<path>`, with `root`
/// absolute, `project` and `asset_id` one plain part each, and `path` (asset-relative, `/`
/// separators) `v<version>/` then plain parts. Anything else is an error, never a path.
pub fn source_path(
    root: &str,
    project: &str,
    asset_id: &str,
    version: &str,
    path: &str,
) -> Result<PathBuf, String> {
    if root.is_empty() || !Path::new(root).is_absolute() {
        return Err("the workspace's root isn't an absolute path".to_string());
    }
    if !plain_part(project) || !plain_part(asset_id) {
        return Err("the project or the asset id isn't one plain part".to_string());
    }
    let mut parts = path.split('/');
    let first = parts.next().unwrap_or_default();
    if version.is_empty() || first != format!("v{version}") || !plain_part(first) {
        return Err("the file isn't in the version's folder".to_string());
    }
    let rest: Vec<&str> = parts.collect();
    if rest.is_empty() || !rest.iter().all(|p| plain_part(p)) {
        return Err("the file's path has a part that isn't plain".to_string());
    }
    let rel = crate::asset_detail::workspace_path(project, asset_id, path);
    Ok(Path::new(root).join(rel.replace('/', "\\")))
}

/// The verdict on a source by its attributes (`None`: there is nothing at the path): a cloud
/// placeholder is `Cloud`, a link or another reparse point `Changed`, a folder or nothing
/// `Missing`.
pub fn attribute_verdict(attributes: Option<u32>) -> Result<(), WhyNot> {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    let Some(a) = attributes else {
        return Err(WhyNot::Missing);
    };
    if a & lil_platform::fs::PLACEHOLDER_ATTRIBUTES != 0 {
        Err(WhyNot::Cloud)
    } else if a & REPARSE_POINT != 0 {
        Err(WhyNot::Changed)
    } else if a & DIRECTORY != 0 {
        Err(WhyNot::Missing)
    } else {
        Ok(())
    }
}

/// Looks at `src` by its attributes alone (`GetFileAttributesW`, no handle, so a placeholder
/// isn't recalled and a link isn't followed), then gives its length.
pub fn check_source(src: &Path) -> Result<u64, WhyNot> {
    // Any failure to read the attributes (nothing there, no access) is a file that isn't there.
    attribute_verdict(lil_platform::fs::attributes(src).ok())?;
    std::fs::symlink_metadata(src)
        .map(|m| m.len())
        .map_err(|_| WhyNot::Missing)
}

fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.to_string())
}

/// `<root>\<sha256>\<name>`: `sha256` 64 lower-case hex digits, `name` one plain part.
pub fn export_path(root: &Path, sha256: &str, name: &str) -> io::Result<PathBuf> {
    if !is_sha256(sha256) {
        return Err(invalid("the hash isn't 64 lower-case hex digits"));
    }
    if !plain_part(name) {
        return Err(invalid("the file's name isn't one plain part"));
    }
    Ok(root.join(sha256).join(name))
}

/// Whether a file of `len` bytes is copied at once, off the GUI thread.
pub fn eager(len: u64) -> bool {
    len > EAGER_BYTES
}

/// The handed-out paths and the one lock of `materialize` and `evict`.
static CACHE: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

fn cache() -> MutexGuard<'static, Option<HashSet<PathBuf>>> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Copies `src` (a file of the workspace at `workspace`) to its entry under the exports folder
/// `root`, or reuses the entry when its file is there with the source's length. The copy goes
/// to a temporary name in the entry's folder and is renamed into place, and it isn't read-only.
/// A `root` inside the workspace is refused. The path is in use for the rest of the run.
pub fn materialize(
    src: &Path,
    workspace: &Path,
    root: &Path,
    sha256: &str,
    name: &str,
) -> io::Result<PathBuf> {
    let mut handed = cache();
    let dest = export_path(root, sha256, name)?;
    if compare_key(root).starts_with(&compare_key(workspace)) {
        return Err(invalid("the exports folder is inside the workspace"));
    }
    let started = Instant::now();
    let len = std::fs::symlink_metadata(src)?.len();
    let reused = std::fs::symlink_metadata(&dest)
        .is_ok_and(|m| m.is_file() && !m.file_type().is_symlink() && m.len() == len);
    if !reused {
        let folder = dest.parent().unwrap_or(root);
        std::fs::create_dir_all(folder)?;
        let tmp = folder.join(format!(
            ".{name}.{}{TMP_SUFFIX}",
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let copied = lil_platform::fs::copy_new(src, &tmp)
            .and_then(|_| lil_platform::fs::set_readonly(&tmp, false))
            .and_then(|()| std::fs::rename(&tmp, &dest));
        if let Err(e) = copied {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    }
    handed.get_or_insert_with(HashSet::new).insert(dest.clone());
    drop(handed);
    log_event(
        "export_made",
        json!({"ms": started.elapsed().as_secs_f64() * 1000.0, "bytes": len, "reused": reused}),
    );
    Ok(dest)
}

/// Removes each entry of `root` whose folder's modified time is more than [`MAX_AGE`] before
/// `now` (never by the file's time, which is the source's) and every leftover temporary file,
/// sparing an entry with a file in `in_use` or handed out in this run. Anything in `root` that
/// isn't an entry's shape (a folder named by 64 hex digits) is left alone, and no link is
/// followed. It returns how many entries and temporary files it removed.
pub fn evict(root: &Path, now: SystemTime, in_use: &[PathBuf]) -> io::Result<usize> {
    let handed = cache();
    let used: HashSet<String> = in_use
        .iter()
        .chain(handed.iter().flatten())
        .map(|p| same_key(p))
        .collect();
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        // DirEntry's metadata on Windows is the entry's own, a link's included (never followed).
        let meta = entry.metadata()?;
        if !is_sha256(&name) || !meta.is_dir() || meta.file_type().is_symlink() || reparse(&meta) {
            continue;
        }
        let folder = entry.path();
        let mut files = Vec::new();
        for f in std::fs::read_dir(&folder)? {
            let f = f?;
            files.push((
                f.path(),
                f.file_name().to_string_lossy().into_owned(),
                f.metadata()?,
            ));
        }
        let busy = files.iter().any(|(p, _, _)| used.contains(&same_key(p)));
        let old = meta
            .modified()
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > MAX_AGE);
        if old && !busy {
            std::fs::remove_dir_all(&folder)?;
            removed += 1;
            continue;
        }
        for (path, file, m) in files {
            if file.starts_with('.') && file.ends_with(TMP_SUFFIX) && m.is_file() && !reparse(&m) {
                std::fs::remove_file(&path)?;
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// The local files a `text/uri-list` names that lie under `root`; `None` when the bytes are over
/// [`MAX_URI_LIST`] or not UTF-8 (then nothing is evicted). A `file://host/` URL is never one.
pub fn in_use_from_uri_list(bytes: &[u8], root: &Path) -> Option<Vec<PathBuf>> {
    if bytes.len() > MAX_URI_LIST {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut under = root.display().to_string().replace('/', "\\").to_lowercase();
    while under.ends_with('\\') {
        under.pop();
    }
    under.push('\\');
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix("file:///") else {
            continue;
        };
        let Some(path) = percent_decode(rest) else {
            continue;
        };
        let path = path.replace('/', "\\");
        if path.to_lowercase().starts_with(&under) {
            out.push(PathBuf::from(path));
        }
    }
    Some(out)
}

/// What the app asks to prepare (the bridge's `prepare(job)`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    /// The workspace's root (`Core.workspace.path`).
    pub root: String,
    pub project: String,
    pub asset_id: String,
    /// The asset's type.
    pub kind: String,
    /// The approved version.
    pub version: String,
    /// The sealed version's ref.
    pub r#ref: String,
    /// The primary file's asset-relative path (`files[].path`).
    pub path: String,
    /// Its hash, "" when the core's answer has none.
    pub sha256: String,
    pub media_kind: String,
    /// The workspace-relative path of the file that shows the asset, or "".
    pub thumb: String,
    /// The exports folder, "" for none.
    pub exports: String,
}

/// A prepared Copy or drag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub ref_json: Vec<u8>,
    /// The exact bytes, when `offers.png`.
    pub png: Option<Vec<u8>>,
    /// Names the file to [`export_file`].
    pub token: String,
    /// The file's name.
    pub name: String,
    pub offers: Offers,
    /// The file is over 64 MiB, and was copied now.
    pub eager: bool,
}

/// Why a prepare failed: a reason the app has words for, or another failure (no words of its own).
#[derive(Debug)]
pub enum Failure {
    Why(WhyNot),
    Other(io::Error),
}

/// Prepares `job` (off the GUI thread): the source's place and attributes, its length, the exact
/// bytes when offered (read once), and the copy at once when [`eager`].
pub fn prepare(job: &Job) -> Result<Prepared, Failure> {
    if job.exports.is_empty() {
        return Err(Failure::Why(WhyNot::NoFolder));
    }
    if job.version.is_empty() {
        return Err(Failure::Why(WhyNot::Unsealed));
    }
    let src = source_path(
        &job.root,
        &job.project,
        &job.asset_id,
        &job.version,
        &job.path,
    )
    .map_err(|why| Failure::Other(invalid(&why)))?;
    let len = check_source(&src).map_err(Failure::Why)?;
    if job.sha256.is_empty() {
        return Err(Failure::Why(WhyNot::NoHash));
    }
    let name = job.path.rsplit('/').next().unwrap_or_default().to_string();
    let root = PathBuf::from(&job.exports);
    export_path(&root, &job.sha256, &name).map_err(Failure::Other)?;
    let offers = offers(&job.media_kind, &name);
    let png = if offers.png {
        Some(read_all(&src).map_err(Failure::Other)?)
    } else {
        None
    };
    let workspace = PathBuf::from(&job.root);
    let eager = eager(len);
    if eager {
        materialize(&src, &workspace, &root, &job.sha256, &name).map_err(Failure::Other)?;
    }
    let ref_json = ref_payload(&[RefItem {
        r#ref: job.r#ref.clone(),
        kind: job.kind.clone(),
        version: job.version.clone(),
        thumb: (!job.thumb.is_empty()).then(|| job.thumb.clone()),
    }]);
    let token = remember(Token {
        src,
        workspace,
        root,
        sha256: job.sha256.clone(),
        name: name.clone(),
    });
    Ok(Prepared {
        ref_json,
        png,
        token,
        name,
        offers,
        eager,
    })
}

/// A file [`prepare`] handed a token for.
#[derive(Debug, Clone)]
struct Token {
    src: PathBuf,
    workspace: PathBuf,
    root: PathBuf,
    sha256: String,
    name: String,
}

static TOKENS: Mutex<Option<HashMap<String, Token>>> = Mutex::new(None);
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// The path of the exported copy behind `token`, made now when it wasn't made at prepare; "" on
/// any failure (one `export_failed` line) and for a token never handed out in this run.
pub fn export_file(token: &str) -> String {
    let Some(t) = tokens().as_ref().and_then(|m| m.get(token).cloned()) else {
        log_event(
            "export_failed",
            json!({"why": format!("{:?}", io::ErrorKind::NotFound)}),
        );
        return String::new();
    };
    if let Err(w) = check_source(&t.src) {
        log_event("export_failed", json!({"why": w.code()}));
        return String::new();
    }
    match materialize(&t.src, &t.workspace, &t.root, &t.sha256, &t.name) {
        Ok(path) => path.display().to_string(),
        Err(e) => {
            log_event("export_failed", json!({"why": format!("{:?}", e.kind())}));
            String::new()
        }
    }
}

/// Not empty, and no drive, root, `\\?\` or `..` part: a path inside the workspace.
fn workspace_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\'])
        && !path.contains(':')
        && path.split(['/', '\\']).all(|p| p != "..")
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// `path` as text to compare: canonical where it exists (its nearest existing folder made
/// canonical, the rest joined on), `\` separators, lower case, with a trailing `\`.
fn compare_key(path: &Path) -> String {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.clone();
    let mut rest = Vec::new();
    let canonical = loop {
        if let Ok(c) = std::fs::canonicalize(&existing) {
            break c;
        }
        match (
            existing.file_name().map(ToOwned::to_owned),
            existing.parent(),
        ) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => break absolute.clone(),
        }
    };
    let mut full = canonical;
    for name in rest.into_iter().rev() {
        full.push(name);
    }
    let text = lil_platform::paths::strip_verbatim(&full)
        .display()
        .to_string();
    let mut key = text.replace('/', "\\").to_lowercase();
    if !key.ends_with('\\') {
        key.push('\\');
    }
    key
}

fn log_event(event: &str, fields: Value) {
    let fields = fields.to_string();
    tracing::info!(target: "app", event, fields, "app event");
}

/// `path` as text that names the same file as another of other case or separators.
fn same_key(path: &Path) -> String {
    path.display().to_string().replace('/', "\\").to_lowercase()
}

fn reparse(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The whole file, read once through a handle that doesn't follow a link.
fn read_all(src: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    lil_platform::fs::open_read_no_follow(src)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn tokens() -> MutexGuard<'static, Option<HashMap<String, Token>>> {
    TOKENS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A new token for `t`: random, and never a path.
fn remember(t: Token) -> String {
    let n = SERIAL.fetch_add(1, Ordering::Relaxed);
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_u64(n);
    let token = format!("x{:016x}{n:x}", h.finish());
    tokens()
        .get_or_insert_with(HashMap::new)
        .insert(token.clone(), t);
    token
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::os::windows::fs::OpenOptionsExt;

    const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// A workspace with one sealed file `v1.0.0/<name>` of `img_a` in `proj`.
    fn workspace(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let ws = tempfile::tempdir().unwrap();
        let src = ws
            .path()
            .join("projects\\proj\\assets\\img_a\\v1.0.0")
            .join(name);
        write(&src, bytes);
        (ws, src)
    }

    fn job(ws: &Path, exports: &Path, name: &str, sha: &str) -> Job {
        Job {
            root: ws.display().to_string(),
            project: "proj".into(),
            asset_id: "img_a".into(),
            kind: "image".into(),
            version: "1.0.0".into(),
            r#ref: format!("lil://0123456789abcdef/proj/img_a@1.0.0#sha256={SHA}"),
            path: format!("v1.0.0/{name}"),
            sha256: sha.into(),
            media_kind: lil_schema::display::media_kind_of(name).as_str().into(),
            thumb: format!("projects/proj/assets/img_a/v1.0.0/{name}"),
            exports: exports.display().to_string(),
        }
    }

    fn set_attributes(path: &Path, attrs: u32) {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
        let w: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `w` is NUL-terminated and outlives the call.
        unsafe {
            SetFileAttributesW(
                windows::core::PCWSTR(w.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(attrs),
            )
        }
        .unwrap();
    }

    fn readonly(path: &Path) -> bool {
        std::fs::metadata(path).unwrap().permissions().readonly()
    }

    /// A day after now, and eight.
    fn days(n: u64) -> SystemTime {
        SystemTime::now() + Duration::from_secs(n * 24 * 60 * 60)
    }

    #[test] // spec: ARCH-043, APP-068
    fn the_ref_payload_is_utf8_json_refs() {
        let items = [
            RefItem {
                r#ref: format!("lil://0123456789abcdef/proj/img_a@1.0.0#sha256={SHA}"),
                kind: "image".into(),
                version: "1.0.0".into(),
                thumb: Some("projects/proj/assets/img_a/v1.0.0/a.png".into()),
            },
            RefItem {
                r#ref: "lil://0123456789abcdef/proj/mdl_b@2.0.0".into(),
                kind: "model".into(),
                version: "2.0.0".into(),
                thumb: None,
            },
            RefItem {
                r#ref: "lil://0123456789abcdef/proj/img_c@1.0.0".into(),
                kind: "image".into(),
                version: "1.0.0".into(),
                thumb: Some("D:\\art\\a.png".into()),
            },
        ];
        let bytes = ref_payload(&items);
        let text = String::from_utf8(bytes).expect("UTF-8");
        let v: Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(
            v,
            json!({"refs": [
                {"ref": format!("lil://0123456789abcdef/proj/img_a@1.0.0#sha256={SHA}"),
                 "type": "image", "version": "1.0.0", "thumb": "projects/proj/assets/img_a/v1.0.0/a.png"},
                {"ref": "lil://0123456789abcdef/proj/mdl_b@2.0.0", "type": "model", "version": "2.0.0"},
                {"ref": "lil://0123456789abcdef/proj/img_c@1.0.0", "type": "image", "version": "1.0.0"},
            ]})
        );
    }

    #[test] // spec: APP-070
    fn export_paths_are_exports_sha256_name() {
        let root = Path::new("C:\\state\\exports");
        assert_eq!(
            export_path(root, SHA, "crane.png").unwrap(),
            Path::new("C:\\state\\exports").join(SHA).join("crane.png")
        );
        for (sha, name) in [
            (&SHA.to_uppercase()[..], "a.png"),
            (&SHA[..63], "a.png"),
            (
                "g123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "a.png",
            ),
            (SHA, ""),
            (SHA, ".."),
            (SHA, "."),
            (SHA, "a/b.png"),
            (SHA, "a\\b.png"),
            (SHA, "c:a.png"),
        ] {
            assert!(export_path(root, sha, name).is_err(), "{sha} {name}");
        }
    }

    #[test] // spec: APP-070
    fn bad_parts_are_refused_never_a_path() {
        let ok = source_path("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0/sub/a.png").unwrap();
        assert_eq!(
            ok,
            Path::new("C:\\ws\\projects\\proj\\assets\\img_a\\v1.0.0\\sub\\a.png")
        );
        let bad: [(&str, &str, &str, &str, &str); 20] = [
            ("ws", "proj", "img_a", "1.0.0", "v1.0.0/a.png"),
            ("", "proj", "img_a", "1.0.0", "v1.0.0/a.png"),
            ("C:\\ws", "", "img_a", "1.0.0", "v1.0.0/a.png"),
            ("C:\\ws", "..", "img_a", "1.0.0", "v1.0.0/a.png"),
            ("C:\\ws", "a/b", "img_a", "1.0.0", "v1.0.0/a.png"),
            ("C:\\ws", "a\\b", "img_a", "1.0.0", "v1.0.0/a.png"),
            ("C:\\ws", "proj", ".", "1.0.0", "v1.0.0/a.png"),
            ("C:\\ws", "proj", "c:x", "1.0.0", "v1.0.0/a.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.1.0/a.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "a.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0/../a.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0/./a.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0//a.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0/"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0/a:b.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0/\\\\?\\C:\\x"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "v1.0.0/a\\..\\b.png"),
            ("C:\\ws", "proj", "img_a", "1/../x", "v1/../x/a.png"),
            ("C:\\ws", "proj", "img_a", "", "v/a.png"),
            ("C:\\ws", "proj", "img_a", "1.0.0", "/v1.0.0/a.png"),
        ];
        for (root, project, asset, version, path) in bad {
            assert!(
                source_path(root, project, asset, version, path).is_err(),
                "{root} {project} {asset} {version} {path}"
            );
        }
    }

    #[test] // spec: APP-070
    fn why_not_for_a_take_nothing_sealed_and_cloud_only() {
        assert_eq!(
            why_not(WhyNot::Take),
            "A take can't be copied. Sign it off first."
        );
        assert_eq!(why_not(WhyNot::Unsealed), "Nothing is signed off yet.");
        assert_eq!(
            why_not(WhyNot::Cloud),
            "This file is in the cloud only. Make it available offline to copy it."
        );
        for w in WhyNot::ALL {
            assert_eq!(WhyNot::from_code(w.code()), Some(w));
            assert!(why_not(w).ends_with('.'));
        }
        assert_eq!(WhyNot::from_code("nope"), None);
    }

    #[test] // spec: APP-068
    fn formats_by_kind_follow_p4c_r35() {
        let all = Offers {
            ref_json: true,
            png: true,
            bitmap: true,
            url: true,
        };
        assert_eq!(offers("image", "a.png"), all);
        assert_eq!(offers("image", "A.PNG"), all);
        let jpeg = Offers { png: false, ..all };
        assert_eq!(offers("image", "a.jpg"), jpeg);
        assert_eq!(offers("image", "a.webp"), jpeg);
        let plain = Offers {
            ref_json: true,
            png: false,
            bitmap: false,
            url: true,
        };
        assert_eq!(
            offers("image", "a.psd"),
            plain,
            "an image the service doesn't render"
        );
        assert_eq!(offers("model_3d", "a.glb"), plain);
        assert_eq!(
            offers("other", "a.png"),
            plain,
            "the kind decides, then the name"
        );
    }

    #[test] // spec: APP-070
    fn placeholders_links_and_missing_files_by_attributes() {
        use lil_platform::fs::PLACEHOLDER_ATTRIBUTES;
        assert_eq!(attribute_verdict(Some(0x20)), Ok(()));
        assert_eq!(attribute_verdict(Some(0x80)), Ok(()), "normal");
        assert_eq!(attribute_verdict(Some(0x1)), Ok(()), "read-only");
        assert_eq!(attribute_verdict(None), Err(WhyNot::Missing));
        assert_eq!(
            attribute_verdict(Some(0x10)),
            Err(WhyNot::Missing),
            "a folder"
        );
        for bit in [0x1000, 0x40000, 0x400000] {
            assert_eq!(PLACEHOLDER_ATTRIBUTES & bit, bit);
            assert_eq!(attribute_verdict(Some(0x20 | bit)), Err(WhyNot::Cloud));
            assert_eq!(
                attribute_verdict(Some(0x20 | 0x400 | bit)),
                Err(WhyNot::Cloud)
            );
        }
        assert_eq!(attribute_verdict(Some(0x20 | 0x400)), Err(WhyNot::Changed));
        assert_eq!(
            attribute_verdict(Some(0x10 | 0x400)),
            Err(WhyNot::Changed),
            "a junction"
        );
    }

    #[test] // spec: APP-070
    fn a_placeholder_a_link_and_a_missing_file_are_never_opened() {
        let dir = tempfile::tempdir().unwrap();
        // An offline file held with no sharing: an open of any kind but an attribute-only one
        // would fail, and a read would recall it.
        let offline = dir.path().join("offline.png");
        write(&offline, b"cloud");
        set_attributes(&offline, 0x1000 | 0x80);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&offline)
            .unwrap();
        assert_eq!(check_source(&offline), Err(WhyNot::Cloud));
        drop(held);
        set_attributes(&offline, 0x80);

        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let junction = dir.path().join("junction");
        lil_platform::fs::create_junction(&junction, &target).unwrap();
        assert_eq!(check_source(&junction), Err(WhyNot::Changed));
        let file = target.join("a.png");
        write(&file, b"png");
        let link = dir.path().join("link.png");
        if std::os::windows::fs::symlink_file(&file, &link).is_ok() {
            assert_eq!(check_source(&link), Err(WhyNot::Changed));
        }
        assert_eq!(
            check_source(&dir.path().join("none.png")),
            Err(WhyNot::Missing)
        );
        assert_eq!(check_source(&target), Err(WhyNot::Missing), "a folder");
        assert_eq!(check_source(&file), Ok(3));
    }

    #[test] // spec: APP-070
    fn files_over_64_mib_are_copied_eagerly() {
        assert!(!eager(0));
        assert!(!eager(64 * 1024 * 1024));
        assert!(eager(64 * 1024 * 1024 + 1));
    }

    #[test] // spec: APP-070
    fn materialize_copies_once_and_reuses_the_entry() {
        let (ws, src) = workspace("a.png", b"the png bytes");
        let exports = tempfile::tempdir().unwrap();
        let first = materialize(&src, ws.path(), exports.path(), SHA, "a.png").unwrap();
        assert_eq!(first, exports.path().join(SHA).join("a.png"));
        assert_eq!(std::fs::read(&first).unwrap(), b"the png bytes");
        // The same length: reused, not copied again (the entry's own bytes stay).
        std::fs::write(&first, b"THE PNG BYTES").unwrap();
        let again = materialize(&src, ws.path(), exports.path(), SHA, "a.png").unwrap();
        assert_eq!(again, first);
        assert_eq!(std::fs::read(&again).unwrap(), b"THE PNG BYTES");
        // Another length: copied again.
        std::fs::write(&first, b"short").unwrap();
        materialize(&src, ws.path(), exports.path(), SHA, "a.png").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"the png bytes");
        let left: Vec<_> = std::fs::read_dir(exports.path().join(SHA))
            .unwrap()
            .collect();
        assert_eq!(left.len(), 1, "no temporary file is left");
    }

    #[test] // spec: APP-070
    fn an_export_is_not_read_only_and_not_under_the_workspace() {
        let (ws, src) = workspace("a.png", b"sealed");
        lil_platform::fs::set_readonly(&src, true).unwrap();
        assert!(readonly(&src));
        let exports = tempfile::tempdir().unwrap();
        let made = materialize(&src, ws.path(), exports.path(), SHA, "a.png").unwrap();
        assert!(!readonly(&made), "the copy isn't read-only");
        assert!(readonly(&src), "the source keeps its mark");
        std::fs::write(&made, b"edited").unwrap();

        // An exports folder inside the workspace (one that exists, and one that doesn't yet).
        for inside in [ws.path().join("projects"), ws.path().join("cache\\exports")] {
            let e = materialize(&src, ws.path(), &inside, SHA, "a.png").unwrap_err();
            assert_eq!(
                e.kind(),
                io::ErrorKind::InvalidInput,
                "{}",
                inside.display()
            );
            assert!(!inside.join(SHA).exists());
        }
        // The same, named with other case and a `..`.
        let sly = PathBuf::from(ws.path().display().to_string().to_uppercase()).join("x\\..\\y");
        assert!(materialize(&src, ws.path(), &sly, SHA, "a.png").is_err());
        lil_platform::fs::set_readonly(&src, false).unwrap();
    }

    #[test] // spec: APP-070
    fn a_half_made_temporary_file_is_cleaned_and_never_reused() {
        let (ws, src) = workspace("a.png", b"0123456789");
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(SHA);
        // A copy cut short by a quit: the source's length under a temporary name.
        let tmp = entry.join(format!(".a.png.7{TMP_SUFFIX}"));
        write(&tmp, b"012345XXXX");
        let made = materialize(&src, ws.path(), exports.path(), SHA, "a.png").unwrap();
        assert_eq!(std::fs::read(&made).unwrap(), b"0123456789");
        assert!(tmp.exists());
        // The clean-up at start removes it at any age, and keeps the fresh entry.
        assert_eq!(evict(exports.path(), SystemTime::now(), &[]).unwrap(), 1);
        assert!(!tmp.exists());
        assert!(made.exists());
    }

    #[test] // spec: APP-070
    fn entries_older_than_7_days_are_evicted() {
        let exports = tempfile::tempdir().unwrap();
        let file = exports.path().join(SHA).join("a.png");
        write(&file, b"x");
        assert_eq!(evict(exports.path(), days(6), &[]).unwrap(), 0);
        assert!(file.exists());
        assert_eq!(evict(exports.path(), days(8), &[]).unwrap(), 1);
        assert!(!exports.path().join(SHA).exists());
    }

    #[test] // spec: APP-070
    fn the_folder_s_time_decides_the_age() {
        // A source years old: its copy keeps the source's modified time.
        let (ws, src) = workspace("old.png", b"old");
        let old = SystemTime::now() - Duration::from_secs(5 * 365 * 24 * 60 * 60);
        std::fs::File::options()
            .write(true)
            .open(&src)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(SHA);
        let file = entry.join("old.png");
        std::fs::create_dir_all(&entry).unwrap();
        lil_platform::fs::copy_new(&src, &file).unwrap();
        assert!(
            std::fs::metadata(&file).unwrap().modified().unwrap() < SystemTime::now() - MAX_AGE
        );
        // Exported today: not evicted the day after.
        assert_eq!(evict(exports.path(), days(1), &[]).unwrap(), 0);
        assert!(file.exists());
        drop(ws);
    }

    #[test] // spec: APP-070
    fn an_entry_in_use_is_never_evicted() {
        let exports = tempfile::tempdir().unwrap();
        let used = exports.path().join(SHA).join("a.png");
        write(&used, b"x");
        let other_sha = "f".repeat(64);
        let other = exports.path().join(&other_sha).join("b.png");
        write(&other, b"y");
        assert_eq!(
            evict(exports.path(), days(8), std::slice::from_ref(&used)).unwrap(),
            1
        );
        assert!(used.exists());
        assert!(!other.exists());

        // What materialize handed out in this run is in use for the rest of the run.
        let (ws, src) = workspace("c.png", b"z");
        let fresh = tempfile::tempdir().unwrap();
        let made = materialize(&src, ws.path(), fresh.path(), SHA, "c.png").unwrap();
        assert_eq!(evict(fresh.path(), days(30), &[]).unwrap(), 0);
        assert!(made.exists());
    }

    #[test] // spec: APP-070
    fn evict_leaves_other_things_and_follows_no_link() {
        let exports = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let kept_file = outside.path().join("keep.png");
        write(&kept_file, b"outside");
        // A link named like an entry, leading out of the folder.
        let link = exports.path().join("e".repeat(64));
        lil_platform::fs::create_junction(&link, outside.path()).unwrap();
        // Things not an entry's shape.
        write(&exports.path().join("notes.txt"), b"n");
        write(&exports.path().join("short").join("a.png"), b"s");
        write(&exports.path().join(SHA.to_uppercase()).join("a.png"), b"u");
        std::fs::create_dir_all(exports.path().join("a".repeat(64) + "x")).unwrap();
        evict(exports.path(), days(30), &[]).unwrap();
        assert!(kept_file.exists(), "nothing behind a link is touched");
        assert!(exports.path().join("notes.txt").exists());
        assert!(exports.path().join("short").join("a.png").exists());
        assert!(
            exports
                .path()
                .join(SHA.to_uppercase())
                .join("a.png")
                .exists()
        );
        assert!(exports.path().join("a".repeat(64) + "x").exists());
        // A missing folder is nothing to do.
        assert_eq!(
            evict(&exports.path().join("none"), days(30), &[]).unwrap(),
            0
        );
    }

    #[test] // spec: APP-070
    fn in_use_comes_from_the_uri_list() {
        let root = Path::new("C:\\State\\exports");
        let list = format!(
            "# a comment\r\nfile:///C:/State/exports/{SHA}/a%20b.png\r\nfile:///C:/other/x.png\r\n\
             file://server/share/State/exports/{SHA}/c.png\r\nfile:///c:/state/EXPORTS/{SHA}/%C3%A9.png\n"
        );
        let got = in_use_from_uri_list(list.as_bytes(), root).unwrap();
        assert_eq!(
            got,
            vec![
                PathBuf::from(format!("C:\\State\\exports\\{SHA}\\a b.png")),
                PathBuf::from(format!("c:\\state\\EXPORTS\\{SHA}\\é.png")),
            ]
        );
        assert_eq!(in_use_from_uri_list(b"", root), Some(Vec::new()));
        assert_eq!(in_use_from_uri_list(&[0xff, 0xfe, 0x00], root), None);
        let big = vec![b'#'; MAX_URI_LIST + 1];
        assert_eq!(in_use_from_uri_list(&big, root), None);
        let edge = vec![b'#'; MAX_URI_LIST];
        assert_eq!(in_use_from_uri_list(&edge, root), Some(Vec::new()));
        // The root itself, or a sibling folder sharing its prefix, isn't under it.
        let sibling =
            format!("file:///C:/State/exports2/{SHA}/a.png\r\nfile:///C:/State/exports\r\n");
        assert_eq!(
            in_use_from_uri_list(sibling.as_bytes(), root),
            Some(Vec::new())
        );
    }

    #[test] // spec: APP-068, APP-070
    fn prepare_offers_by_kind_and_copies_lazily() {
        let png = b"\x89PNG\r\n\x1a\n not really".to_vec();
        let (ws, _src) = workspace("a.png", &png);
        let exports = tempfile::tempdir().unwrap();
        let p = prepare(&job(ws.path(), exports.path(), "a.png", SHA)).unwrap();
        assert_eq!(p.png.as_deref(), Some(&png[..]));
        assert_eq!(p.name, "a.png");
        assert!(p.offers.png && p.offers.bitmap && p.offers.url && p.offers.ref_json);
        assert!(!p.eager);
        let refs: Value = serde_json::from_slice(&p.ref_json).unwrap();
        assert_eq!(
            refs["refs"][0]["thumb"],
            "projects/proj/assets/img_a/v1.0.0/a.png"
        );
        assert_eq!(refs["refs"][0]["type"], "image");
        assert!(
            !exports.path().join(SHA).exists(),
            "nothing is copied before a program asks"
        );
        assert!(!p.token.contains('\\') && !p.token.contains('/'));
        let path = export_file(&p.token);
        assert_eq!(PathBuf::from(&path), exports.path().join(SHA).join("a.png"));
        assert_eq!(std::fs::read(&path).unwrap(), png);
        assert_eq!(export_file(&p.token), path, "asked again: the same entry");

        let (ws2, _src2) = workspace("a.jpg", b"jpeg");
        let j = prepare(&job(ws2.path(), exports.path(), "a.jpg", SHA)).unwrap();
        assert_eq!(j.png, None);
        assert!(j.offers.bitmap && !j.offers.png);
    }

    #[test] // spec: APP-070
    fn prepare_says_why_not() {
        let (ws, src) = workspace("a.png", b"png");
        let exports = tempfile::tempdir().unwrap();
        let why = |j: &Job| match prepare(j) {
            Err(Failure::Why(w)) => Some(w),
            _ => None,
        };
        let base = job(ws.path(), exports.path(), "a.png", SHA);
        assert_eq!(
            why(&Job {
                exports: String::new(),
                ..base.clone()
            }),
            Some(WhyNot::NoFolder)
        );
        assert_eq!(
            why(&Job {
                version: String::new(),
                ..base.clone()
            }),
            Some(WhyNot::Unsealed)
        );
        assert_eq!(
            why(&Job {
                sha256: String::new(),
                ..base.clone()
            }),
            Some(WhyNot::NoHash)
        );
        assert_eq!(
            why(&job(ws.path(), exports.path(), "b.png", SHA)),
            Some(WhyNot::Missing)
        );
        set_attributes(&src, 0x1000 | 0x80);
        assert_eq!(why(&base), Some(WhyNot::Cloud));
        set_attributes(&src, 0x80);
        assert!(matches!(
            prepare(&Job {
                path: "v1.0.0/../a.png".into(),
                ..base.clone()
            }),
            Err(Failure::Other(_))
        ));
        assert!(prepare(&base).is_ok());
    }

    #[test] // spec: APP-070
    fn export_file_with_an_unknown_token_is_empty() {
        assert_eq!(export_file(""), "");
        assert_eq!(export_file("x0000000000000000"), "");
        assert_eq!(export_file("C:\\Windows\\win.ini"), "");
    }
}
