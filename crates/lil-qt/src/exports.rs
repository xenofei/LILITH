//! The exported copies behind Copy's and a drag's file URL (APP-068, APP-070; P4c-R19, P4c-R35;
//! Appendix J "Clipboard and drag-out"). These "exports" are copies of a sealed version's primary
//! file in the app's exports folder, not the CSV and bundle writes that `wait_for_exports` waits
//! for at quit.
//!
//! - **The source** ([`source_path`]): `<workspace root>\projects\<project>\assets\<asset_id>\<path>`
//!   by [`crate::asset_detail::workspace_path`]'s rule, each part checked on its text first.
//!   [`check_source`] looks at it by its attributes alone, never opening it: a cloud placeholder,
//!   a link (a name-surrogate reparse point, the core's rule) and a missing file are refused
//!   ([`WhyNot`]).
//! - **The signed-off bytes or nothing**: every byte handed out is checked against the core's
//!   `sha256`. The copy streams through one handle that follows no link, checked again by its
//!   attributes, hashing as it goes; the "PNG" bytes are hashed the same way. A mismatch is
//!   `Changed`, and nothing is left.
//! - **What each kind offers** ([`offers`], P4c-R35) and **the ref payload** ([`ref_payload`],
//!   ARCH-043: `{"refs":[{"ref","type","version","thumb"?}]}`).
//! - **The cache** (`<exports>\<sha256>\<name>`, [`export_path`]): [`materialize`] copies the
//!   source in through a temporary name, never read-only and never under the workspace, and
//!   reuses an entry only when it is known unchanged (this run wrote or hashed it, and its length
//!   and modified time are what they were then); any other entry is hashed first. [`evict`]
//!   removes the entries whose folder is older than 7 days, sparing those in use, and temporary
//!   files older than a day. The lock is held to look up and record an entry, to rename a copy
//!   into place, and through `evict`; a copy runs unlocked. Every path `materialize` hands out
//!   in this run stays in use for the rest of the run.
//! - **Prepared files** ([`prepare`], [`export_file`]): the bridge prepares a Copy or a drag off
//!   the GUI thread and gets a token; the shim's lazy file URL asks [`export_file`] by that token
//!   when a program wants the file, and the copy is made then (at once for a file over 64 MiB,
//!   [`eager`]). The tokens are forgotten when the workspace changes ([`forget_tokens`]).
//!
//! Log lines name no path, file name or hash: `export_made {ms, bytes, reused}` and
//! `export_failed {why}`.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use lil_protocol::codes::APP_UPKEEP_FAILED;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// An entry whose folder is older than this is removed at app start.
pub const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// A primary file over this many bytes is copied at once, off the GUI thread ([`eager`]).
pub const EAGER_BYTES: u64 = 64 * 1024 * 1024;
/// The most a `text/uri-list` read at start may hold.
pub const MAX_URI_LIST: usize = 1024 * 1024;
/// The temporary copies' suffix (`.<process id>.<n>.lil-tmp` in the entry's folder).
const TMP_SUFFIX: &str = ".lil-tmp";
/// The temporary copy's sharing while it is written: `FILE_SHARE_READ | FILE_SHARE_DELETE`, so no
/// other program writes to it, and it can still be renamed into place.
const SHARE_READ_DELETE: u32 = 0x1 | 0x4;
/// A temporary file younger than this may be a copy under way: [`evict`] leaves it.
const TMP_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// How much of a file is read at a time while it is hashed.
const CHUNK: usize = 1024 * 1024;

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

/// One plain part of a path: not empty, not ending in `.` or a space (so not `.` or `..`), none
/// of `<>:"/\|?*` or a control character, and not a device's name.
pub fn plain_part(part: &str) -> bool {
    !part.is_empty()
        && !part.ends_with(['.', ' '])
        && !part.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        && !device_name(part)
}

/// A name Windows keeps for a device, whatever its case and extension (`aux.png` is the device
/// too): `CON`, `PRN`, `AUX`, `NUL`, `COM1` to `COM9`, `LPT1` to `LPT9`, `CONIN$`, `CONOUT$`.
fn device_name(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let numbered = stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && matches!(stem.as_bytes()[3], b'1'..=b'9');
    numbered
        || matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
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

/// The verdict on a source by its attributes (`None`: there is nothing at the path), by the
/// core's rule: any placeholder attribute is `Cloud`; a reparse point whose `tag` (read only for
/// one; `None` when it can't be read) is a name surrogate, or can't be read, is a link and
/// `Changed`; another reparse point is fine (its bytes decide); a folder or nothing is `Missing`.
pub fn attribute_verdict(
    attributes: Option<u32>,
    tag: impl FnOnce() -> Option<u32>,
) -> Result<(), WhyNot> {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    let Some(a) = attributes else {
        return Err(WhyNot::Missing);
    };
    if a & lil_platform::fs::PLACEHOLDER_ATTRIBUTES != 0 {
        Err(WhyNot::Cloud)
    } else if a & REPARSE_POINT != 0 && tag().is_none_or(lil_platform::fs::is_name_surrogate) {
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
    attribute_verdict(lil_platform::fs::attributes(src).ok(), || {
        lil_platform::fs::reparse_tag(src).ok().flatten()
    })?;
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
    #[cfg(test)]
    if let Some(limit) = TEST_EAGER.get() {
        return len > limit;
    }
    len > EAGER_BYTES
}

/// An entry's length and modified time when this run wrote or hashed it.
type Stamp = (u64, SystemTime);

/// The paths handed out in this run (in use for the rest of it) and the entries known unchanged.
#[derive(Default)]
struct Cache {
    handed: HashSet<PathBuf>,
    stamps: HashMap<PathBuf, Stamp>,
}

/// The lock of `materialize`'s look-ups, records and renames, and of `evict`.
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);

fn cache() -> MutexGuard<'static, Cache> {
    CACHE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A regular file's stamp; `None` for anything else or nothing.
fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    (meta.is_file() && !reparse(&meta)).then_some((meta.len(), meta.modified().ok()?))
}

/// Copies `src` (a file of the workspace at `workspace`) to its entry under the exports folder
/// `root`: the signed-off bytes (`sha256`) or nothing. A `root` inside the workspace is refused,
/// and so is an entry folder that is a reparse point (looked at before the folder is made, and
/// again after) or lies in the workspace (a link planted in the exports folder). An entry with more than one name is never reused: that name is removed and
/// the entry written fresh. Otherwise an entry is reused as it is when this run wrote or hashed it
/// and its length and modified time are unchanged since; any other entry is hashed, and reused
/// when it matches. Else the source is copied through [`copy_checked`] to a temporary name in the
/// entry's folder (unlocked) and renamed into place while its handle is still open, replacing the
/// entry; the stamp is the handle's, and the copy isn't read-only. A rename that fails while an
/// entry that hashes right is there (another export of the same file won the race) answers that
/// entry. An entry that is read-only is replaced like one with more than one name. The path is in
/// use for the rest of the run.
pub fn materialize(
    src: &Path,
    workspace: &Path,
    root: &Path,
    sha256: &str,
    name: &str,
) -> Result<PathBuf, Failure> {
    materialize_with(src, workspace, root, sha256, name, false)
}

/// [`materialize`]; with `only_known`, an entry not known unchanged is never hashed or copied:
/// that answers `WouldBlock` (a file over the eager limit, asked for on the asking thread).
fn materialize_with(
    src: &Path,
    workspace: &Path,
    root: &Path,
    sha256: &str,
    name: &str,
    only_known: bool,
) -> Result<PathBuf, Failure> {
    let dest = export_path(root, sha256, name).map_err(Failure::Other)?;
    let in_workspace = || Failure::Other(invalid("the exports folder is inside the workspace"));
    let workspace_key = compare_key(workspace);
    if compare_key(root).starts_with(&workspace_key) {
        return Err(in_workspace());
    }
    // In use from here, so `evict` leaves its folder.
    cache().handed.insert(dest.clone());
    let folder = dest.parent().unwrap_or(root);
    // A link planted as the entry's folder is refused before anything is made through it (making
    // the folder would follow it to ask whether it is one); and again once it is made. Only the
    // entry's folder is checked: the exports folder `root` is the app's own state folder, so it
    // isn't (a link there, such as a state folder moved with a junction, is followed).
    if std::fs::symlink_metadata(folder).is_ok_and(|m| reparse(&m)) {
        return Err(in_workspace());
    }
    std::fs::create_dir_all(folder).map_err(Failure::Other)?;
    let planted = std::fs::symlink_metadata(folder).map_or(true, |m| reparse(&m));
    if planted || compare_key(folder).starts_with(&workspace_key) {
        return Err(in_workspace());
    }
    let started = Instant::now();
    // Never reused: an entry with more than one name, or one marked read-only.
    let stale = lil_platform::fs::links(&dest).is_ok_and(|n| n > 1)
        || std::fs::symlink_metadata(&dest).is_ok_and(|m| m.permissions().readonly());
    let known = {
        let now = stamp_of(&dest);
        cache()
            .stamps
            .get(&dest)
            .copied()
            .filter(|s| !stale && now == Some(*s))
    };
    if only_known && known.is_none() {
        return Err(Failure::Other(io::Error::new(
            io::ErrorKind::WouldBlock,
            "a file over the eager limit is copied only by Copy",
        )));
    }
    if stale {
        // Only this name goes: the file's other names (a sealed file's) are left as they are.
        let _ = std::fs::remove_file(&dest);
    }
    let (bytes, reused) = if let Some((len, _)) = known {
        (len, true)
    } else if let Some(stamp) = hashed_entry(&dest, sha256) {
        cache().stamps.insert(dest.clone(), stamp);
        (stamp.0, true)
    } else {
        let (out, tmp, len) = copy_checked(src, folder, sha256)?;
        // Renamed while its handle is open (no other program can write to it), and stamped from
        // that handle.
        let placed = (|| {
            let mut cache = cache();
            std::fs::rename(&tmp, &dest)?;
            let meta = out.metadata()?;
            cache
                .stamps
                .insert(dest.clone(), (meta.len(), meta.modified()?));
            io::Result::Ok(())
        })();
        drop(out);
        if let Err(e) = placed {
            let _ = std::fs::remove_file(&tmp);
            let Some(stamp) = hashed_entry(&dest, sha256) else {
                return Err(Failure::Other(e));
            };
            cache().stamps.insert(dest.clone(), stamp);
            (stamp.0, true)
        } else {
            (len, false)
        }
    };
    log_event(
        "export_made",
        json!({"ms": started.elapsed().as_secs_f64() * 1000.0, "bytes": bytes, "reused": reused}),
    );
    Ok(dest)
}

/// The stamp of the entry `dest` when it is a regular file with one name whose bytes hash to
/// `sha256`.
fn hashed_entry(dest: &Path, sha256: &str) -> Option<Stamp> {
    stamp_of(dest)?;
    if lil_platform::fs::links(dest).ok()? != 1 {
        return None;
    }
    let mut file = open_checked(dest).ok()?;
    let meta = file.metadata().ok()?;
    // A read-only entry is never handed out, also when it couldn't be removed.
    if meta.permissions().readonly() {
        return None;
    }
    let stamp = (meta.len(), meta.modified().ok()?);
    let (hash, _) = hash_through(&mut file, |_| Ok(())).ok()?;
    (hash == sha256).then_some(stamp)
}

/// Opens `path` without following a link, then checks the handle by [`attribute_verdict`]
/// (still no placeholder, still no link).
fn open_checked(path: &Path) -> Result<File, Failure> {
    let file = lil_platform::fs::open_read_no_follow(path).map_err(Failure::Other)?;
    let attributes = lil_platform::fs::identity_of(&file)
        .map_err(Failure::Other)?
        .attributes;
    attribute_verdict(Some(attributes), || {
        lil_platform::fs::reparse_tag_of(&file).ok().flatten()
    })
    .map_err(Failure::Why)?;
    Ok(file)
}

/// Reads `file` to its end, handing each piece to `out`, and gives the bytes' SHA-256 (lower-case
/// hex) and length.
fn hash_through(
    file: &mut File,
    mut out: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<(String, u64)> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut len = 0u64;
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        hasher.update(&buf[..n]);
        out(&buf[..n])?;
        len += n as u64;
    }
    let hex = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok((hex, len))
}

/// Copies `src` into a new temporary file in `folder` ([`create_temporary`]) through one handle of
/// `src` ([`open_checked`]), hashing as it goes, and gives the temporary file's handle, still open
/// (no other program may write to it while it is, [`SHARE_READ_DELETE`]), its path and the length.
/// Bytes that don't hash to `sha256` are `Changed`; a copy under way when the app closes stops
/// (`Interrupted`); on any failure the temporary file is removed.
fn copy_checked(src: &Path, folder: &Path, sha256: &str) -> Result<(File, PathBuf, u64), Failure> {
    let mut file = open_checked(src)?;
    let (tmp, mut out) = create_temporary(folder).map_err(Failure::Other)?;
    #[cfg(test)]
    let mut first = true;
    let streamed = hash_through(&mut file, |piece| {
        if closing() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        out.write_all(piece)?;
        #[cfg(test)]
        if std::mem::take(&mut first) {
            paused(src, &tmp);
        }
        Ok(())
    });
    let failure = match streamed {
        Ok((hash, len)) if hash == sha256 => return Ok((out, tmp, len)),
        Ok(_) => Failure::Why(WhyNot::Changed),
        Err(e) => Failure::Other(e),
    };
    drop(out);
    let _ = std::fs::remove_file(&tmp);
    Err(failure)
}

/// A new temporary file in `folder`, `.<process id>.<n>.lil-tmp` (never the file's name, so any
/// name fits, and never a name an earlier run left), opened for writing with
/// [`SHARE_READ_DELETE`]. A name that is taken all the same moves on to the next number, at most
/// eight times in all.
fn create_temporary(folder: &Path) -> io::Result<(PathBuf, File)> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut tries = 1;
    loop {
        let tmp = folder.join(format!(
            ".{}.{}{TMP_SUFFIX}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        match File::options()
            .write(true)
            .create_new(true)
            .share_mode(SHARE_READ_DELETE)
            .open(&tmp)
        {
            Ok(out) => return Ok((tmp, out)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && tries < 8 => tries += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Whether the app is closing, so a copy under way stops ([`crate::csv::WRITES`]).
fn closing() -> bool {
    #[cfg(test)]
    if TEST_CLOSING.get() {
        return true;
    }
    crate::csv::WRITES.closing()
}

/// Each folder of `src` below `workspace`, top down (the file's own last part is
/// [`check_source`]'s), judged by its own attributes, following nothing: the first name surrogate
/// (a junction, a symbolic link, a mount point; or a tag that can't be read) is `Changed`, and
/// nothing at or below it is opened, listed or canonicalised. A folder with a cloud-files tag is
/// an ordinary folder; a part that isn't there is left to the later checks, and one whose
/// attributes can't be read for another reason is `Changed`. The workspace root and everything
/// above it aren't judged: the owner chose them.
fn inside_workspace(src: &Path, workspace: &Path) -> Result<(), WhyNot> {
    const REPARSE_POINT: u32 = 0x400;
    let Some(folders) = src.parent().and_then(|p| p.strip_prefix(workspace).ok()) else {
        return Err(WhyNot::Changed);
    };
    let mut folder = workspace.to_path_buf();
    for part in folders {
        folder.push(part);
        let attributes = match lil_platform::fs::attributes(&folder) {
            Ok(attributes) => attributes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            // Not readable, so not known to be no link: refused, not passed on to be followed.
            Err(_) => return Err(WhyNot::Changed),
        };
        if attributes & REPARSE_POINT != 0
            && lil_platform::fs::reparse_tag(&folder)
                .ok()
                .flatten()
                .is_none_or(lil_platform::fs::is_name_surrogate)
        {
            return Err(WhyNot::Changed);
        }
    }
    Ok(())
}

/// The whole file, read once through [`open_checked`] and hashed; its bytes when `keep` (else
/// none kept). Bytes that don't hash to `sha256` are `Changed`.
fn read_checked(src: &Path, sha256: &str, keep: bool) -> Result<Vec<u8>, Failure> {
    let mut file = open_checked(src)?;
    let mut bytes = Vec::new();
    let (hash, _) = hash_through(&mut file, |piece| {
        if keep {
            bytes.extend_from_slice(piece);
        }
        Ok(())
    })
    .map_err(Failure::Other)?;
    if hash == sha256 {
        Ok(bytes)
    } else {
        Err(Failure::Why(WhyNot::Changed))
    }
}

/// `.<process id>.<n>.lil-tmp`, the shape of [`create_temporary`]'s names, or `.<name>.<n>.lil-tmp`,
/// the shape earlier builds gave them (a leftover is still removed after its day).
fn temporary_shaped(file: &str) -> bool {
    let Some(inner) = file
        .strip_prefix('.')
        .and_then(|f| f.strip_suffix(TMP_SUFFIX))
    else {
        return false;
    };
    inner.rsplit_once('.').is_some_and(|(name, n)| {
        plain_part(name) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
    })
}

/// The eviction's operation, for its reports and passes (Appendix M "App reports").
pub fn evict_at() -> crate::diagnostics::At {
    crate::diagnostics::At::process("exports.evict")
}

/// What the eviction couldn't remove: logged and reported (`app.upkeep_failed`), and counted in
/// `skips`.
fn skipped(e: &io::Error, skips: &mut usize) {
    tracing::warn!(kind = ?e.kind(), "an export wasn't removed");
    crate::diagnostics::report(
        &APP_UPKEEP_FAILED,
        &evict_at(),
        "An export copy the app no longer needs wasn't removed.",
        crate::diagnostics::io_data(e),
    );
    *skips += 1;
}

/// Removes each entry of `root` whose folder's modified time is more than [`MAX_AGE`] before
/// `now` (never by the file's time, which is the source's), sparing an entry with a file in
/// `in_use` or handed out in this run, and every temporary file ([`temporary_shaped`]) more than
/// a day old (a younger one may be a copy under way) that isn't itself in use or handed out (a
/// sealed file may be named like one). Anything in `root` that isn't an entry's
/// shape (a folder named by 64 hex digits) is left alone, and no link is followed. What can't be
/// removed is logged, reported (`app.upkeep_failed`, Appendix M "App reports") and passed over;
/// an eviction that removes all it should passes. It returns how many entries and temporary files
/// it removed.
pub fn evict(root: &Path, now: SystemTime, in_use: &[PathBuf]) -> io::Result<usize> {
    let cache = cache();
    // Each file in use and its entry's folder (an entry's folder is a name in `root`, its files a
    // level below, so the two kinds of key never meet).
    let busy: HashSet<String> = in_use
        .iter()
        .chain(cache.handed.iter())
        .flat_map(|p| [Some(same_key(p)), p.parent().map(same_key)])
        .flatten()
        .collect();
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let older = |t: io::Result<SystemTime>, age: Duration| {
        t.ok()
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|a| a > age)
    };
    let mut removed = 0;
    let mut skips = 0;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                skipped(&e, &mut skips);
                continue;
            }
        };
        let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
            continue;
        };
        // DirEntry's metadata on Windows is the entry's own, a link's included (never followed).
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !is_sha256(&name) || !meta.is_dir() || meta.file_type().is_symlink() || reparse(&meta) {
            continue;
        }
        let folder = entry.path();
        if older(meta.modified(), MAX_AGE) && !busy.contains(&same_key(&folder)) {
            match std::fs::remove_dir_all(&folder) {
                Ok(()) => removed += 1,
                Err(e) => skipped(&e, &mut skips),
            }
            continue;
        }
        let files = match std::fs::read_dir(&folder) {
            Ok(files) => files,
            Err(e) => {
                skipped(&e, &mut skips);
                continue;
            }
        };
        for f in files.flatten() {
            let Ok(m) = f.metadata() else {
                continue;
            };
            let file = f.file_name().to_string_lossy().into_owned();
            if temporary_shaped(&file)
                && m.is_file()
                && !reparse(&m)
                && older(m.modified(), TMP_MAX_AGE)
                && !busy.contains(&same_key(&f.path()))
            {
                match std::fs::remove_file(f.path()) {
                    Ok(()) => removed += 1,
                    Err(e) => skipped(&e, &mut skips),
                }
            }
        }
    }
    if skips == 0 {
        crate::diagnostics::passed(&APP_UPKEEP_FAILED, &evict_at());
    }
    Ok(removed)
}

/// The local files a `text/uri-list` names that lie under `root`; `None` when the bytes are over
/// [`MAX_URI_LIST`] or not UTF-8 (then nothing is evicted). The scheme is read in any case, the
/// host must be empty or `localhost`, and `.` and `..` are resolved on the text (no disk access).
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
        let Some(rest) = line
            .get(..7)
            .filter(|scheme| scheme.eq_ignore_ascii_case("file://"))
            .map(|_| &line[7..])
        else {
            continue;
        };
        let Some((host, rest)) = rest.split_once('/') else {
            continue;
        };
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            continue;
        }
        let Some(path) = percent_decode(rest) else {
            continue;
        };
        let path = resolve_dots(&path.replace('/', "\\"));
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
    /// The exact bytes, when `offers.png` (never for a file over 64 MiB).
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

impl Failure {
    /// What a log line says: the reason's code or the error's kind, never a path.
    pub fn code(&self) -> String {
        match self {
            Failure::Why(w) => w.code().to_string(),
            Failure::Other(e) => format!("{:?}", e.kind()),
        }
    }
}

/// Prepares `job` (off the GUI thread): the exports folder (made when it isn't there), the
/// source's place and attributes, its length, its hash (every file up to 64 MiB; the exact bytes
/// are kept when offered, never for a file over 64 MiB, which is offered as a file), and the copy
/// at once when [`eager`] (which hashes it). An exports folder that is the workspace or lies in it
/// is `NoFolder`, and nothing is made; a source with a link on the way below the workspace
/// ([`inside_workspace`]) is `Changed`, and nothing behind the link is touched. A failure writes one `export_failed {why}` line.
pub fn prepare(job: &Job) -> Result<Prepared, Failure> {
    let outcome = prepare_checked(job);
    if let Err(f) = &outcome {
        log_event("export_failed", json!({"why": f.code()}));
    }
    outcome
}

fn prepare_checked(job: &Job) -> Result<Prepared, Failure> {
    let exports = Path::new(&job.exports);
    if job.exports.is_empty()
        || compare_key(exports).starts_with(&compare_key(Path::new(&job.root)))
        || std::fs::create_dir_all(exports).is_err()
    {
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
    inside_workspace(&src, Path::new(&job.root)).map_err(Failure::Why)?;
    let len = check_source(&src).map_err(Failure::Why)?;
    if job.sha256.is_empty() {
        return Err(Failure::Why(WhyNot::NoHash));
    }
    let name = job.path.rsplit('/').next().unwrap_or_default().to_string();
    let root = PathBuf::from(&job.exports);
    export_path(&root, &job.sha256, &name).map_err(Failure::Other)?;
    let eager = eager(len);
    let mut offers = offers(&job.media_kind, &name);
    offers.png &= !eager;
    // Every file up to 64 MiB is hashed now, so a changed one is refused at Copy; a larger one is
    // hashed by its copy, below.
    let png = if eager {
        None
    } else {
        let bytes = read_checked(&src, &job.sha256, offers.png)?;
        offers.png.then_some(bytes)
    };
    let workspace = PathBuf::from(&job.root);
    if eager {
        materialize(&src, &workspace, &root, &job.sha256, &name)?;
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

#[cfg(not(test))]
static TOKENS: Mutex<Option<HashMap<String, Token>>> = Mutex::new(None);
static SERIAL: AtomicU64 = AtomicU64::new(0);

/// Forgets every token handed out so far: the workspace QML shows changed
/// ([`crate::requests::ShownWorkspace::apply`]), and a file of the workspace left is no longer
/// exported. A forgotten token is answered as an unknown one.
pub fn forget_tokens() {
    with_tokens(|m| *m = None);
}

/// The path of the exported copy behind `token`, made now when it wasn't made at prepare; "" on
/// any failure (one `export_failed` line) and for a token never handed out in this run.
pub fn export_file(token: &str) -> String {
    match export(token) {
        Ok(path) => path.display().to_string(),
        Err(f) => {
            log_event("export_failed", json!({"why": f.code()}));
            String::new()
        }
    }
}

/// The exported copy behind `token`: the source checked again (no link on the way,
/// [`inside_workspace`]; its attributes), then [`materialize`]d. A file over the eager limit is never copied or hashed here
/// (the asking thread): only its entry known unchanged is handed out.
fn export(token: &str) -> Result<PathBuf, Failure> {
    let Some(t) = with_tokens(|m| m.as_ref().and_then(|m| m.get(token).cloned())) else {
        return Err(Failure::Other(io::ErrorKind::NotFound.into()));
    };
    inside_workspace(&t.src, &t.workspace).map_err(Failure::Why)?;
    let len = check_source(&t.src).map_err(Failure::Why)?;
    materialize_with(
        &t.src,
        &t.workspace,
        &t.root,
        &t.sha256,
        &t.name,
        eager(len),
    )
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
    #[cfg(test)]
    LOGGED.with_borrow_mut(|l| l.push((event.to_string(), fields.clone())));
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

/// `path` (`\` separators) with each `.` part dropped and each `..` part taking the one before
/// it, never the first (the drive).
fn resolve_dots(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('\\') {
        match part {
            "." => {}
            ".." => {
                if parts.len() > 1 {
                    parts.pop();
                }
            }
            _ => parts.push(part),
        }
    }
    parts.join("\\")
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

/// A copy held in the middle (tests): the next copy of `src` says where it is writing on
/// `reached`, then waits for `go`.
#[cfg(test)]
struct Pause {
    src: PathBuf,
    reached: std::sync::mpsc::Sender<PathBuf>,
    go: std::sync::mpsc::Receiver<()>,
}

/// The copies to hold. The copy runs on a thread of its own, so this is shared by every test
/// running at once: each adds its own, and none replaces another's.
#[cfg(test)]
static PAUSES: Mutex<Vec<Pause>> = Mutex::new(Vec::new());

// Seams for the tests, on the test's own thread: the eager limit lowered (no test makes a file
// over 64 MiB), the app closing, the log lines written, and the tokens handed out (so a test that
// forgets them, as a workspace switch does, never forgets another test's).
#[cfg(test)]
thread_local! {
    static TEST_EAGER: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    static TEST_CLOSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static LOGGED: std::cell::RefCell<Vec<(String, Value)>> = const { std::cell::RefCell::new(Vec::new()) };
    static TEST_TOKENS: std::cell::RefCell<Option<HashMap<String, Token>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn paused(src: &Path, tmp: &Path) {
    let pause = {
        let mut pauses = PAUSES.lock().unwrap_or_else(PoisonError::into_inner);
        pauses
            .iter()
            .position(|p| p.src == src)
            .map(|i| pauses.swap_remove(i))
    };
    if let Some(p) = pause {
        let _ = p.reached.send(tmp.to_path_buf());
        let _ = p.go.recv();
    }
}

/// Runs `f` on the tokens handed out: the app's one map, shared by its threads ([`prepare`] runs
/// off the GUI thread, [`export_file`] on it).
#[cfg(not(test))]
fn with_tokens<R>(f: impl FnOnce(&mut Option<HashMap<String, Token>>) -> R) -> R {
    f(&mut TOKENS.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Runs `f` on the tokens handed out on this test's thread.
#[cfg(test)]
fn with_tokens<R>(f: impl FnOnce(&mut Option<HashMap<String, Token>>) -> R) -> R {
    TEST_TOKENS.with_borrow_mut(f)
}

/// A new token for `t`: random, and never a path.
fn remember(t: Token) -> String {
    let n = SERIAL.fetch_add(1, Ordering::Relaxed);
    let mut h = std::hash::RandomState::new().build_hasher();
    h.write_u64(n);
    let token = format!("x{:016x}{n:x}", h.finish());
    with_tokens(|m| m.get_or_insert_with(HashMap::new).insert(token.clone(), t));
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

    fn sha_of(bytes: &[u8]) -> String {
        lil_schema::sha256_hex(bytes)
    }

    fn why(r: Result<impl std::fmt::Debug, Failure>) -> WhyNot {
        match r {
            Err(Failure::Why(w)) => w,
            other => panic!("expected a reason, got {other:?}"),
        }
    }

    fn other_kind(r: Result<impl std::fmt::Debug, Failure>) -> io::ErrorKind {
        match r {
            Err(Failure::Other(e)) => e.kind(),
            other => panic!("expected an error, got {other:?}"),
        }
    }

    /// Every name under `dir`, folders and files, recursively ("" for a missing folder).
    fn tree(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries {
                let e = e.unwrap();
                out.push(e.file_name().to_string_lossy().into_owned());
                if e.file_type().unwrap().is_dir() {
                    out.extend(tree(&e.path()));
                }
            }
        }
        out
    }

    fn set_modified(path: &Path, t: SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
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
    fn plain_parts_refuse_controls_trailing_spaces_and_device_names() {
        for ok in [
            "a.png",
            "console.png",
            "auxiliary.png",
            "com10",
            "lpt.png",
            "nul_a.png",
            "con-1",
            ".a.png",
        ] {
            assert!(plain_part(ok), "{ok}");
        }
        for bad in [
            "",
            "a\u{7}b",
            "a\tb",
            "a ",
            "a.png ",
            "a.",
            "CON",
            "con",
            "PRN",
            "aux",
            "NUL",
            "aux.png",
            "nul.tar.gz",
            "Com1",
            "COM9.txt",
            "lpt1",
            "LPT9.png",
            "CONIN$",
            "conout$.log",
        ] {
            assert!(!plain_part(bad), "{bad:?}");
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
        use lil_platform::fs::{IO_REPARSE_TAG_MOUNT_POINT, PLACEHOLDER_ATTRIBUTES};
        let no_tag = || -> Option<u32> { panic!("a tag is read only for a reparse point") };
        assert_eq!(attribute_verdict(Some(0x20), no_tag), Ok(()));
        assert_eq!(attribute_verdict(Some(0x80), no_tag), Ok(()), "normal");
        assert_eq!(attribute_verdict(Some(0x1), no_tag), Ok(()), "read-only");
        assert_eq!(attribute_verdict(None, no_tag), Err(WhyNot::Missing));
        assert_eq!(
            attribute_verdict(Some(0x10), no_tag),
            Err(WhyNot::Missing),
            "a folder"
        );
        // 1. Any placeholder attribute is Cloud, whatever else is set.
        for bit in [0x1000, 0x40000, 0x400000] {
            assert_eq!(PLACEHOLDER_ATTRIBUTES & bit, bit);
            assert_eq!(
                attribute_verdict(Some(0x20 | bit), no_tag),
                Err(WhyNot::Cloud)
            );
            assert_eq!(
                attribute_verdict(Some(0x20 | 0x400 | bit), || Some(0x9000_101A)),
                Err(WhyNot::Cloud)
            );
        }
        // 3. A reparse point whose tag isn't a name surrogate (a cloud file's, a deduplicated
        // file's) is fine: its bytes decide.
        for tag in [0x9000_101A, 0x8000_0013, 0x8000_0017] {
            assert!(!lil_platform::fs::is_name_surrogate(tag));
            assert_eq!(
                attribute_verdict(Some(0x20 | 0x400), || Some(tag)),
                Ok(()),
                "{tag:x}"
            );
        }
        // 4. A name surrogate (a junction, a symbolic link), or a tag that can't be read, is Changed.
        for tag in [IO_REPARSE_TAG_MOUNT_POINT, 0xA000_000C] {
            assert_eq!(
                attribute_verdict(Some(0x20 | 0x400), || Some(tag)),
                Err(WhyNot::Changed),
                "{tag:x}"
            );
            assert_eq!(
                attribute_verdict(Some(0x10 | 0x400), || Some(tag)),
                Err(WhyNot::Changed),
                "a junction {tag:x}"
            );
        }
        assert_eq!(
            attribute_verdict(Some(0x20 | 0x400), || None),
            Err(WhyNot::Changed)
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
        let bytes = b"the png bytes";
        let sha = sha_of(bytes);
        let (ws, src) = workspace("a.png", bytes);
        let exports = tempfile::tempdir().unwrap();
        let first = materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert_eq!(first, exports.path().join(&sha).join("a.png"));
        assert_eq!(std::fs::read(&first).unwrap(), bytes);
        // Unchanged since this run wrote it: reused as it is.
        let again = materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert_eq!(again, first);
        // Edited at the same length (an editor's save moves the modified time): not reused,
        // replaced by a checked copy.
        std::fs::write(&first, b"THE PNG BYTES").unwrap();
        set_modified(&first, SystemTime::now() + Duration::from_secs(5));
        materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), bytes);
        // Another length: replaced too.
        std::fs::write(&first, b"short").unwrap();
        materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), bytes);
        assert_eq!(
            tree(&exports.path().join(&sha)),
            ["a.png"],
            "no temporary file is left"
        );
    }

    #[test] // spec: APP-070
    fn an_entry_from_an_earlier_run_is_hashed_before_it_is_reused() {
        let bytes = b"made in an earlier run";
        let sha = sha_of(bytes);
        let (ws, src) = workspace("a.png", bytes);
        // The right bytes, from an earlier run (made by hand): reused without a copy, so its
        // modified time stays.
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(&sha).join("a.png");
        write(&entry, bytes);
        let then = SystemTime::now() - Duration::from_secs(3600);
        set_modified(&entry, then);
        assert_eq!(
            materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap(),
            entry
        );
        assert_eq!(std::fs::metadata(&entry).unwrap().modified().unwrap(), then);
        // Other bytes of the same length, from an earlier run: replaced by a checked copy.
        let stale = tempfile::tempdir().unwrap();
        let entry = stale.path().join(&sha).join("a.png");
        write(&entry, b"MADE IN AN EARLIER RUN");
        materialize(&src, ws.path(), stale.path(), &sha, "a.png").unwrap();
        assert_eq!(std::fs::read(&entry).unwrap(), bytes);
        // A changed entry another program holds: the export fails, and no temporary file stays.
        let held = tempfile::tempdir().unwrap();
        let entry = held.path().join(&sha).join("a.png");
        write(&entry, b"MADE IN AN EARLIER RUN");
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&entry)
            .unwrap();
        let r = materialize(&src, ws.path(), held.path(), &sha, "a.png");
        assert!(matches!(r, Err(Failure::Other(_))), "{r:?}");
        drop(lock);
        assert_eq!(tree(&held.path().join(&sha)), ["a.png"]);
    }

    #[test] // spec: APP-070
    fn a_source_whose_bytes_don_t_match_is_changed_and_leaves_nothing() {
        let wrong = sha_of(b"the bytes that were signed off");
        // The "PNG" bytes read at prepare.
        let (ws, _src) = workspace("a.png", b"\x89PNG\r\n\x1a\n edited since");
        let exports = tempfile::tempdir().unwrap();
        assert_eq!(
            why(prepare(&job(ws.path(), exports.path(), "a.png", &wrong))),
            WhyNot::Changed
        );
        // Any other kind up to 64 MiB, hashed at prepare too (a JPEG, a text file).
        for name in ["a.jpg", "notes.txt"] {
            let (ws, _src) = workspace(name, b"edited since");
            assert_eq!(
                why(prepare(&job(ws.path(), exports.path(), name, &wrong))),
                WhyNot::Changed,
                "{name}"
            );
        }
        // The lazy copy, when a program asks for the file: still the last word.
        let bytes = b"glTF as signed off";
        let (ws, src) = workspace("a.glb", bytes);
        let p = prepare(&job(ws.path(), exports.path(), "a.glb", &sha_of(bytes))).unwrap();
        std::fs::write(&src, b"glTF edited since").unwrap();
        assert_eq!(why(export(&p.token)), WhyNot::Changed);
        assert_eq!(export_file(&p.token), "");
        assert_eq!(
            tree(&exports.path().join(sha_of(bytes))),
            Vec::<String>::new()
        );
        // The eager copy of a file over 64 MiB.
        let (ws, src) = workspace("big.glb", b"");
        std::fs::File::options()
            .write(true)
            .open(&src)
            .unwrap()
            .set_len(EAGER_BYTES + 1)
            .unwrap();
        assert_eq!(
            why(prepare(&job(ws.path(), exports.path(), "big.glb", &wrong))),
            WhyNot::Changed
        );
        assert_eq!(
            tree(&exports.path().join(&wrong)),
            Vec::<String>::new(),
            "nothing is left"
        );
    }

    #[test] // spec: APP-070
    fn materialize_checks_the_handle_it_copies_through() {
        let bytes = b"offline";
        let (ws, src) = workspace("a.png", bytes);
        let exports = tempfile::tempdir().unwrap();
        // Gone offline after every earlier check: the handle's attributes refuse it.
        set_attributes(&src, 0x1000 | 0x80);
        let r = materialize(&src, ws.path(), exports.path(), &sha_of(bytes), "a.png");
        set_attributes(&src, 0x80);
        assert_eq!(why(r), WhyNot::Cloud);
        assert_eq!(
            tree(&exports.path().join(sha_of(bytes))),
            Vec::<String>::new()
        );
    }

    #[test] // spec: APP-070
    fn the_temporary_file_can_t_be_written_by_another_program() {
        let bytes = vec![5u8; 3 * 1024 * 1024];
        let sha = sha_of(&bytes);
        let (ws, src) = workspace("held.png", &bytes);
        let exports = tempfile::tempdir().unwrap();
        let (reached_tx, reached) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        PAUSES.lock().unwrap().push(Pause {
            src: src.clone(),
            reached: reached_tx,
            go: go_rx,
        });
        let (wsp, root, sha2) = (
            ws.path().to_path_buf(),
            exports.path().to_path_buf(),
            sha.clone(),
        );
        let s2 = src.clone();
        let copy = std::thread::spawn(move || materialize(&s2, &wsp, &root, &sha2, "held.png"));
        let tmp = reached
            .recv_timeout(Duration::from_secs(10))
            .expect("the copy began");
        let other = std::fs::OpenOptions::new().write(true).open(&tmp);
        go.send(()).unwrap();
        let made = copy.join().unwrap().unwrap();
        assert_eq!(
            other.map(|_| ()).map_err(|e| e.raw_os_error()),
            Err(Some(32)),
            "another handle can't write it"
        );
        assert_eq!(std::fs::read(&made).unwrap(), bytes);
        // The stamp recorded is the handle's: held now with no sharing (so it can't be opened to
        // be hashed), the entry is still known unchanged and reused.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&made)
            .unwrap();
        let again = materialize(&src, ws.path(), exports.path(), &sha, "held.png");
        drop(lock);
        assert_eq!(again.unwrap(), made);
    }

    #[test] // spec: APP-070
    fn a_planted_link_never_makes_the_export_the_workspace_s_file() {
        let bytes = b"sealed bytes";
        let sha = sha_of(bytes);
        let (ws, src) = workspace("a.png", bytes);
        let version = src.parent().unwrap().to_path_buf();
        let refused = |r: Result<PathBuf, Failure>| other_kind(r) == io::ErrorKind::InvalidInput;
        // The entry folder a junction to the version's folder: the entry would be the sealed file.
        let one = tempfile::tempdir().unwrap();
        lil_platform::fs::create_junction(&one.path().join(&sha), &version).unwrap();
        assert!(refused(materialize(
            &src,
            ws.path(),
            one.path(),
            &sha,
            "a.png"
        )));
        // A junction to an empty folder in the workspace: nothing is written there.
        let two = tempfile::tempdir().unwrap();
        let cache = ws.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        lil_platform::fs::create_junction(&two.path().join(&sha), &cache).unwrap();
        assert!(refused(materialize(
            &src,
            ws.path(),
            two.path(),
            &sha,
            "a.png"
        )));
        assert_eq!(tree(&cache), Vec::<String>::new());
        // A junction anywhere else: refused as well, and nothing is written where it points.
        let elsewhere = tempfile::tempdir().unwrap();
        let four = tempfile::tempdir().unwrap();
        lil_platform::fs::create_junction(&four.path().join(&sha), elsewhere.path()).unwrap();
        assert!(refused(materialize(
            &src,
            ws.path(),
            four.path(),
            &sha,
            "a.png"
        )));
        assert_eq!(tree(elsewhere.path()), Vec::<String>::new());
        // A hard link to the (read-only) sealed file planted as the entry: never reused; its
        // name is removed and the entry written fresh, with one name.
        lil_platform::fs::set_readonly(&src, true).unwrap();
        let three = tempfile::tempdir().unwrap();
        let entry = three.path().join(&sha).join("a.png");
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::hard_link(&src, &entry).unwrap();
        assert_eq!(lil_platform::fs::links(&src).unwrap(), 2);
        let made = materialize(&src, ws.path(), three.path(), &sha, "a.png").unwrap();
        assert_eq!(made, entry);
        assert_eq!(
            lil_platform::fs::links(&entry).unwrap(),
            1,
            "the entry has one name"
        );
        assert_eq!(
            lil_platform::fs::links(&src).unwrap(),
            1,
            "the sealed file is down to one"
        );
        assert_eq!(std::fs::read(&src).unwrap(), bytes);
        assert!(readonly(&src), "the sealed file keeps its mark");
        assert!(!readonly(&entry));
        lil_platform::fs::set_readonly(&src, false).unwrap();
    }

    #[test] // spec: APP-070
    fn a_junction_planted_as_the_entry_folder_is_refused_before_it_is_followed() {
        let bytes = b"sealed bytes";
        let sha = sha_of(bytes);
        let (ws, src) = workspace("a.png", bytes);
        let away = tempfile::tempdir().unwrap();
        // To a folder that isn't there: following it to ask whether it is a folder would answer
        // that something else is in the way; refused as planted, and nothing is made where it
        // points.
        let gone = away.path().join("gone");
        let exports = tempfile::tempdir().unwrap();
        lil_platform::fs::create_junction(&exports.path().join(&sha), &gone).unwrap();
        assert_eq!(
            other_kind(materialize(&src, ws.path(), exports.path(), &sha, "a.png")),
            io::ErrorKind::InvalidInput
        );
        assert!(!gone.exists(), "nothing is made behind the junction");
        // To a folder that is there: refused the same way, and the folder is left as it was.
        let there = away.path().join("there");
        std::fs::create_dir(&there).unwrap();
        let exports = tempfile::tempdir().unwrap();
        lil_platform::fs::create_junction(&exports.path().join(&sha), &there).unwrap();
        assert_eq!(
            other_kind(materialize(&src, ws.path(), exports.path(), &sha, "a.png")),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(tree(&there), Vec::<String>::new());
    }

    #[test] // spec: APP-070
    fn a_lost_race_answers_the_good_entry() {
        let bytes = vec![9u8; 3 * 1024 * 1024];
        let sha = sha_of(&bytes);
        let (ws, src) = workspace("race.png", &bytes);
        let exports = tempfile::tempdir().unwrap();
        let (reached_tx, reached) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        PAUSES.lock().unwrap().push(Pause {
            src: src.clone(),
            reached: reached_tx,
            go: go_rx,
        });
        let (s2, wsp, root, sha2) = (
            src.clone(),
            ws.path().to_path_buf(),
            exports.path().to_path_buf(),
            sha.clone(),
        );
        let first = std::thread::spawn(move || materialize(&s2, &wsp, &root, &sha2, "race.png"));
        reached
            .recv_timeout(Duration::from_secs(10))
            .expect("the first copy began");
        // The second export of the same hash finishes first, and a program reads its entry with
        // no delete sharing, so the first one's rename fails.
        let made = materialize(&src, ws.path(), exports.path(), &sha, "race.png").unwrap();
        let reader = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1)
            .open(&made)
            .unwrap();
        go.send(()).unwrap();
        let answer = first.join().unwrap();
        drop(reader);
        assert_eq!(answer.unwrap(), made, "the good entry is the answer");
        assert_eq!(
            tree(&exports.path().join(&sha)),
            ["race.png"],
            "no temporary file is left"
        );
    }

    /// The log lines written on this thread since the last call: (event, fields).
    fn logged() -> Vec<(String, Value)> {
        LOGGED.with_borrow_mut(std::mem::take)
    }

    #[test] // spec: APP-070
    fn a_leftover_temporary_file_or_a_long_name_doesn_t_block_an_export() {
        let bytes = b"leftovers";
        let sha = sha_of(bytes);
        let (ws, src) = workspace("a.png", bytes);
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(&sha);
        // Left by a run killed mid-copy, under the names this run takes first.
        let pid = std::process::id();
        let leftovers: Vec<PathBuf> = (0..3)
            .map(|n| entry.join(format!(".{pid}.{n}{TMP_SUFFIX}")))
            .chain([entry.join(format!(".a.png.0{TMP_SUFFIX}"))])
            .collect();
        for l in &leftovers {
            write(l, b"half");
        }
        let made = materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert_eq!(std::fs::read(&made).unwrap(), bytes);
        assert!(
            leftovers.iter().all(|l| l.exists()),
            "never reused or removed"
        );
        // A 250-character name exports.
        let long = format!("{}.png", "n".repeat(246));
        let (ws, src) = workspace(&long, bytes);
        let exports = tempfile::tempdir().unwrap();
        let made = materialize(&src, ws.path(), exports.path(), &sha, &long).unwrap();
        assert_eq!(std::fs::read(&made).unwrap(), bytes);
    }

    #[test] // spec: APP-070
    fn a_read_only_entry_is_replaced_never_handed_out() {
        let bytes = b"marked";
        let sha = sha_of(bytes);
        let (ws, src) = workspace("a.png", bytes);
        // An earlier run's entry with the right bytes, marked read-only.
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(&sha).join("a.png");
        write(&entry, bytes);
        lil_platform::fs::set_readonly(&entry, true).unwrap();
        let made = materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert_eq!(made, entry);
        assert!(!readonly(&made), "replaced by a fresh copy");
        assert_eq!(std::fs::read(&made).unwrap(), bytes);
        // This run's own entry, marked since it was written (its stamp unchanged).
        lil_platform::fs::set_readonly(&made, true).unwrap();
        let again = materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert!(!readonly(&again));
        assert_eq!(std::fs::read(&again).unwrap(), bytes);
        // Marked, and held by another program so that it can't be removed or replaced: a failure,
        // never the read-only entry.
        lil_platform::fs::set_readonly(&again, true).unwrap();
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            File::options()
                .read(true)
                .share_mode(1)
                .open(&again)
                .unwrap()
        };
        assert!(materialize(&src, ws.path(), exports.path(), &sha, "a.png").is_err());
        drop(held);
        let leftovers = std::fs::read_dir(entry.parent().unwrap()).unwrap().count();
        assert_eq!(leftovers, 1, "no temporary copy is left beside the entry");
        lil_platform::fs::set_readonly(&again, false).unwrap();
    }

    #[test] // spec: APP-070
    fn an_exports_folder_in_the_workspace_is_no_folder_and_nothing_is_made() {
        let bytes = b"inside";
        let (ws, _src) = workspace("a.png", bytes);
        let state = ws.path().join("state");
        let inside = state.join("exports");
        let j = job(ws.path(), &inside, "a.png", &sha_of(bytes));
        assert_eq!(why(prepare(&j)), WhyNot::NoFolder);
        assert!(!state.exists(), "nothing is made in the workspace");
        let j = job(ws.path(), ws.path(), "a.png", &sha_of(bytes));
        assert_eq!(why(prepare(&j)), WhyNot::NoFolder);
    }

    #[test] // spec: APP-070, P4c-R19
    fn a_large_file_is_copied_only_by_the_eager_path() {
        TEST_EAGER.set(Some(1000));
        let bytes = vec![7u8; 2000];
        let sha = sha_of(&bytes);
        let (ws, _src) = workspace("big.glb", &bytes);
        let exports = tempfile::tempdir().unwrap();
        let p = prepare(&job(ws.path(), exports.path(), "big.glb", &sha)).unwrap();
        assert!(p.eager);
        let entry = exports.path().join(&sha).join("big.glb");
        // Known unchanged: handed out.
        assert_eq!(export(&p.token).unwrap(), entry);
        // Changed since: never copied again on the asking thread.
        std::fs::write(&entry, b"rewritten in place").unwrap();
        set_modified(&entry, SystemTime::now() + Duration::from_secs(5));
        logged();
        assert_eq!(export_file(&p.token), "");
        let lines = logged();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].0, "export_failed");
        assert_eq!(std::fs::read(&entry).unwrap(), b"rewritten in place");
        // Gone since: nothing is made.
        std::fs::remove_file(&entry).unwrap();
        assert_eq!(export_file(&p.token), "");
        assert!(!entry.exists());
        TEST_EAGER.set(None);
    }

    #[test] // spec: APP-070
    fn a_quit_stops_a_copy_under_way() {
        let bytes = b"quitting";
        let sha = sha_of(bytes);
        let (ws, src) = workspace("a.png", bytes);
        let exports = tempfile::tempdir().unwrap();
        TEST_CLOSING.set(true);
        let r = materialize(&src, ws.path(), exports.path(), &sha, "a.png");
        TEST_CLOSING.set(false);
        assert_eq!(other_kind(r), io::ErrorKind::Interrupted);
        assert_eq!(
            tree(&exports.path().join(&sha)),
            Vec::<String>::new(),
            "nothing is left"
        );
    }

    #[test] // spec: APP-070
    fn a_failed_prepare_writes_one_export_failed_line() {
        let (ws, _src) = workspace("a.png", b"edited since");
        let exports = tempfile::tempdir().unwrap();
        logged();
        let wrong = sha_of(b"signed off");
        assert_eq!(
            why(prepare(&job(ws.path(), exports.path(), "a.png", &wrong))),
            WhyNot::Changed
        );
        assert_eq!(
            logged(),
            [("export_failed".to_string(), json!({"why": "changed"}))]
        );
        assert_eq!(
            why(prepare(&job(ws.path(), exports.path(), "none.png", &wrong))),
            WhyNot::Missing
        );
        assert_eq!(
            logged(),
            [("export_failed".to_string(), json!({"why": "missing"}))]
        );
    }

    /// Moves the folder `up` levels above `src` (1: the version's folder, 2: the asset's) into
    /// `into`, and puts a junction to it where it was: the same file, with its right bytes, behind
    /// a link.
    fn plant(src: &Path, up: usize, into: &Path) {
        let folder = src.ancestors().nth(up).unwrap().to_path_buf();
        let moved = into.join(folder.file_name().unwrap());
        std::fs::create_dir_all(into).unwrap();
        std::fs::rename(&folder, &moved).unwrap();
        lil_platform::fs::create_junction(&folder, &moved).unwrap();
    }

    #[test] // spec: APP-070
    fn a_link_on_the_way_is_changed_without_being_followed() {
        let bytes = b"behind a link";
        let sha = sha_of(bytes);
        let exports = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        // At the asset's folder and at the version's, leading out of the workspace or to another
        // folder in it.
        for (up, out) in [(2, true), (1, true), (2, false), (1, false)] {
            let case = format!("up {up}, out {out}");
            let (ws, src) = workspace("a.png", bytes);
            let into = if out {
                outside.path().join(format!("{up}"))
            } else {
                ws.path().join("stash")
            };
            plant(&src, up, &into);
            // Held with no sharing where it really is: opening it would fail otherwise.
            let real = into.join(
                src.strip_prefix(src.ancestors().nth(up + 1).unwrap())
                    .unwrap(),
            );
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&real)
                .unwrap();
            logged();
            let j = job(ws.path(), exports.path(), "a.png", &sha);
            assert_eq!(why(prepare(&j)), WhyNot::Changed, "{case}");
            assert_eq!(
                logged(),
                [("export_failed".to_string(), json!({"why": "changed"}))],
                "{case}"
            );
            drop(held);
            // Planted after prepare: export_file gives nothing.
            let (ws, src) = workspace("a.png", bytes);
            let p = prepare(&job(ws.path(), exports.path(), "a.png", &sha)).unwrap();
            let into = if out {
                outside.path().join(format!("later{up}"))
            } else {
                ws.path().join("stash")
            };
            plant(&src, up, &into);
            logged();
            assert_eq!(export_file(&p.token), "", "{case}");
            assert_eq!(
                logged(),
                [("export_failed".to_string(), json!({"why": "changed"}))],
                "{case}"
            );
        }
        assert_eq!(tree(&exports.path().join(&sha)), Vec::<String>::new());
    }

    #[test] // spec: APP-070
    fn a_plain_tree_and_a_workspace_reached_through_a_link_pass() {
        let bytes = b"plain";
        let sha = sha_of(bytes);
        let exports = tempfile::tempdir().unwrap();
        let (ws, _src) = workspace("a.png", bytes);
        let p = prepare(&job(ws.path(), exports.path(), "a.png", &sha)).unwrap();
        assert_ne!(export_file(&p.token), "");
        // The workspace root itself a junction: the owner chose it, so it isn't judged.
        let other = tempfile::tempdir().unwrap();
        let door = other.path().join("ws");
        lil_platform::fs::create_junction(&door, ws.path()).unwrap();
        let p = prepare(&job(&door, exports.path(), "a.png", &sha)).unwrap();
        assert_ne!(export_file(&p.token), "");
    }

    #[test] // spec: APP-070
    fn export_checks_the_source_again() {
        let bytes = b"glTF";
        let (ws, src) = workspace("a.glb", bytes);
        let exports = tempfile::tempdir().unwrap();
        let p = prepare(&job(ws.path(), exports.path(), "a.glb", &sha_of(bytes))).unwrap();
        // Gone offline since, and held with no sharing: refused by its attributes, never opened.
        set_attributes(&src, 0x1000 | 0x80);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&src)
            .unwrap();
        assert_eq!(why(export(&p.token)), WhyNot::Cloud);
        drop(held);
        set_attributes(&src, 0x80);
        assert!(export(&p.token).is_ok());
    }

    #[test] // spec: APP-070
    fn one_copy_doesn_t_hold_up_another() {
        let slow_bytes = vec![7u8; 3 * 1024 * 1024];
        let (ws, slow) = workspace("slow.png", &slow_bytes);
        let fast = ws
            .path()
            .join("projects\\proj\\assets\\img_a\\v1.0.0\\fast.png");
        write(&fast, b"fast");
        let exports = tempfile::tempdir().unwrap();
        let (reached_tx, reached) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        PAUSES.lock().unwrap().push(Pause {
            src: slow.clone(),
            reached: reached_tx,
            go: go_rx,
        });
        let (wsp, root, sha) = (
            ws.path().to_path_buf(),
            exports.path().to_path_buf(),
            sha_of(&slow_bytes),
        );
        let held = std::thread::spawn(move || materialize(&slow, &wsp, &root, &sha, "slow.png"));
        let tmp = reached
            .recv_timeout(Duration::from_secs(10))
            .expect("the copy began");
        // Held in the middle: written to a temporary name, never to the final one.
        assert!(tmp.exists());
        assert!(
            !exports
                .path()
                .join(sha_of(&slow_bytes))
                .join("slow.png")
                .exists()
        );
        // Another export completes meanwhile.
        let (done_tx, done) = std::sync::mpsc::channel();
        let (wsp, root) = (ws.path().to_path_buf(), exports.path().to_path_buf());
        std::thread::spawn(move || {
            let _ = done_tx.send(materialize(
                &fast,
                &wsp,
                &root,
                &sha_of(b"fast"),
                "fast.png",
            ));
        });
        let other = done.recv_timeout(Duration::from_secs(10));
        go.send(()).unwrap();
        let made = held.join().unwrap().unwrap();
        assert!(
            other
                .expect("the other export completed while one was held")
                .is_ok()
        );
        assert_eq!(std::fs::read(made).unwrap(), slow_bytes);
    }

    #[test] // spec: APP-070
    fn an_export_is_not_read_only_and_not_under_the_workspace() {
        let (ws, src) = workspace("a.png", b"sealed");
        let sha = sha_of(b"sealed");
        lil_platform::fs::set_readonly(&src, true).unwrap();
        assert!(readonly(&src));
        let exports = tempfile::tempdir().unwrap();
        let made = materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert!(!readonly(&made), "the copy isn't read-only");
        assert!(readonly(&src), "the source keeps its mark");
        std::fs::write(&made, b"edited").unwrap();

        // An exports folder inside the workspace (one that exists, and one that doesn't yet).
        for inside in [ws.path().join("projects"), ws.path().join("cache\\exports")] {
            let r = materialize(&src, ws.path(), &inside, &sha, "a.png");
            assert_eq!(
                other_kind(r),
                io::ErrorKind::InvalidInput,
                "{}",
                inside.display()
            );
            assert!(!inside.join(&sha).exists());
        }
        // The same, named with other case and a `..`.
        let sly = PathBuf::from(ws.path().display().to_string().to_uppercase()).join("x\\..\\y");
        assert!(materialize(&src, ws.path(), &sly, &sha, "a.png").is_err());
        // The same, reached through a junction that leads into the workspace.
        let outside = tempfile::tempdir().unwrap();
        let door = outside.path().join("door");
        lil_platform::fs::create_junction(&door, ws.path()).unwrap();
        let through = door.join("cache\\exports");
        let r = materialize(&src, ws.path(), &through, &sha, "a.png");
        assert_eq!(other_kind(r), io::ErrorKind::InvalidInput);
        assert!(
            !ws.path().join("cache").exists(),
            "nothing is made in the workspace"
        );
        lil_platform::fs::set_readonly(&src, false).unwrap();
    }

    #[test] // spec: APP-070
    fn a_half_made_temporary_file_is_cleaned_and_never_reused() {
        let (ws, src) = workspace("a.png", b"0123456789");
        let sha = sha_of(b"0123456789");
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(&sha);
        // A copy cut short by a quit: the source's length under a temporary name.
        let tmp = entry.join(format!(".a.png.7{TMP_SUFFIX}"));
        write(&tmp, b"012345XXXX");
        let made = materialize(&src, ws.path(), exports.path(), &sha, "a.png").unwrap();
        assert_eq!(std::fs::read(&made).unwrap(), b"0123456789");
        assert!(tmp.exists());
        // A young temporary file may be a copy under way: the clean-up leaves it.
        assert_eq!(evict(exports.path(), SystemTime::now(), &[]).unwrap(), 0);
        assert!(tmp.exists());
        // Older than a day, it goes, and the fresh entry stays.
        assert_eq!(evict(exports.path(), days(2), &[]).unwrap(), 1);
        assert!(!tmp.exists());
        assert!(made.exists());
    }

    #[test] // spec: APP-070
    fn evict_removes_only_temporary_shaped_files_from_a_young_entry() {
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(SHA);
        let names = [
            "a.png",
            "notes.txt",
            "a.png.lil-tmp",
            ".a.png.lil-tmp",
            ".a.png.x7.lil-tmp",
            ".a.png.7.lil-tmp.png",
            "..7.lil-tmp",
        ];
        for name in names {
            write(&entry.join(name), b"x");
        }
        write(&entry.join(format!(".b.png.12{TMP_SUFFIX}")), b"x");
        write(&entry.join(format!(".4321.12{TMP_SUFFIX}")), b"x");
        assert_eq!(evict(exports.path(), days(2), &[]).unwrap(), 2);
        let mut left = tree(&entry);
        left.sort_unstable();
        let mut want: Vec<String> = names.iter().map(|n| (*n).to_string()).collect();
        want.sort_unstable();
        assert_eq!(left, want);
    }

    #[test] // spec: APP-070
    fn evict_logs_what_it_can_t_remove_and_goes_on() {
        let exports = tempfile::tempdir().unwrap();
        let first = exports.path().join("0".repeat(64)).join("a.png");
        let second = exports.path().join("f".repeat(64)).join("b.png");
        write(&first, b"held");
        write(&second, b"free");
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&first)
            .unwrap();
        assert_eq!(evict(exports.path(), days(8), &[]).unwrap(), 1);
        assert!(
            !second.exists(),
            "the clean-up went on past the one it couldn't remove"
        );
        drop(held);
        assert!(first.exists());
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
        let made = materialize(&src, ws.path(), fresh.path(), &sha_of(b"z"), "c.png").unwrap();
        assert_eq!(evict(fresh.path(), days(30), &[]).unwrap(), 0);
        assert!(made.exists());
    }

    #[test] // spec: APP-070
    fn a_temporary_shaped_file_in_use_is_never_evicted() {
        // A sealed file may itself be named like a temporary copy: its entry's file is then
        // temporary-shaped, and it is in use like any other.
        let exports = tempfile::tempdir().unwrap();
        let entry = exports.path().join(SHA);
        let used = entry.join(format!(".a.png.7{TMP_SUFFIX}"));
        let leftover = entry.join(format!(".b.png.8{TMP_SUFFIX}"));
        write(&used, b"x");
        write(&leftover, b"x");
        assert_eq!(
            evict(exports.path(), days(2), std::slice::from_ref(&used)).unwrap(),
            1
        );
        assert!(used.exists(), "named in use: kept");
        assert!(!leftover.exists(), "a leftover beside it still goes");

        // Handed out by materialize in this run: in use too.
        let name = format!(".c.png.9{TMP_SUFFIX}");
        let (ws, src) = workspace(&name, b"z");
        let fresh = tempfile::tempdir().unwrap();
        let made = materialize(&src, ws.path(), fresh.path(), &sha_of(b"z"), &name).unwrap();
        assert_eq!(evict(fresh.path(), days(2), &[]).unwrap(), 0);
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
        assert!(
            std::fs::symlink_metadata(&link).is_ok(),
            "the link itself is left alone"
        );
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
        // Any case of the scheme, an empty host or `localhost`, and `..` resolved (on the text).
        let spelled = format!(
            "FILE:///C:/State/exports/{SHA}/a.png\r\nFile://localhost/C:/State/exports/{SHA}/b.png\r\n\
             file://LOCALHOST/C:/State/other/../exports/{SHA}/c.png\r\n\
             file:///C:/State/exports/{SHA}/./d.png\r\nfile:///C:/State/exports/../other/e.png\r\n\
             file:///C:/State/exports/{SHA}/../../../x.png\r\nfile://elsewhere/C:/State/exports/{SHA}/f.png\r\n"
        );
        assert_eq!(
            in_use_from_uri_list(spelled.as_bytes(), root).unwrap(),
            vec![
                PathBuf::from(format!("C:\\State\\exports\\{SHA}\\a.png")),
                PathBuf::from(format!("C:\\State\\exports\\{SHA}\\b.png")),
                PathBuf::from(format!("C:\\State\\exports\\{SHA}\\c.png")),
                PathBuf::from(format!("C:\\State\\exports\\{SHA}\\d.png")),
            ]
        );
    }

    #[test] // spec: APP-068, APP-070
    fn prepare_offers_by_kind_and_copies_lazily() {
        let png = b"\x89PNG\r\n\x1a\n not really".to_vec();
        let sha = sha_of(&png);
        let (ws, _src) = workspace("a.png", &png);
        let exports = tempfile::tempdir().unwrap();
        let p = prepare(&job(ws.path(), exports.path(), "a.png", &sha)).unwrap();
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
            !exports.path().join(&sha).exists(),
            "nothing is copied before a program asks"
        );
        assert!(!p.token.contains('\\') && !p.token.contains('/'));
        let path = export_file(&p.token);
        assert_eq!(
            PathBuf::from(&path),
            exports.path().join(&sha).join("a.png")
        );
        assert_eq!(std::fs::read(&path).unwrap(), png);
        assert_eq!(export_file(&p.token), path, "asked again: the same entry");

        let (ws2, _src2) = workspace("a.jpg", b"jpeg");
        let j = prepare(&job(ws2.path(), exports.path(), "a.jpg", &sha_of(b"jpeg"))).unwrap();
        assert_eq!(j.png, None);
        assert!(j.offers.bitmap && !j.offers.png);
    }

    #[test] // spec: APP-068, APP-070
    fn a_png_over_64_mib_is_offered_as_a_file_not_bytes() {
        let (ws, src) = workspace("huge.png", b"");
        std::fs::File::options()
            .write(true)
            .open(&src)
            .unwrap()
            .set_len(EAGER_BYTES + 1)
            .unwrap();
        let sha = sha_of(&vec![0u8; usize::try_from(EAGER_BYTES).unwrap() + 1]);
        let exports = tempfile::tempdir().unwrap();
        let p = prepare(&job(ws.path(), exports.path(), "huge.png", &sha)).unwrap();
        assert!(p.eager);
        assert_eq!(p.png, None, "no \"PNG\" bytes");
        assert_eq!(
            p.offers,
            Offers {
                ref_json: true,
                png: false,
                bitmap: true,
                url: true
            }
        );
        let made = exports.path().join(&sha).join("huge.png");
        assert_eq!(std::fs::metadata(made).unwrap().len(), EAGER_BYTES + 1);
    }

    #[test] // spec: APP-070
    fn prepare_says_why_not() {
        let (ws, src) = workspace("a.png", b"png");
        let exports = tempfile::tempdir().unwrap();
        let why = |j: &Job| match prepare(j) {
            Err(Failure::Why(w)) => Some(w),
            _ => None,
        };
        let base = job(ws.path(), exports.path(), "a.png", &sha_of(b"png"));
        assert_eq!(
            why(&Job {
                exports: String::new(),
                ..base.clone()
            }),
            Some(WhyNot::NoFolder)
        );
        // A folder that can't be made (a file is in its place): the same words.
        let blocked = exports.path().join("blocked");
        write(&blocked, b"a file");
        assert_eq!(
            why(&Job {
                exports: blocked.join("exports").display().to_string(),
                ..base.clone()
            }),
            Some(WhyNot::NoFolder)
        );
        // A folder that isn't there yet is made.
        let later = exports.path().join("later\\exports");
        assert!(
            prepare(&Job {
                exports: later.display().to_string(),
                ..base.clone()
            })
            .is_ok()
        );
        assert!(later.is_dir());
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
            why(&job(ws.path(), exports.path(), "b.png", &sha_of(b"png"))),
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
    fn a_token_made_in_one_workspace_is_refused_after_a_switch() {
        let bytes = b"made in the first workspace";
        let sha = sha_of(bytes);
        let (ws, _src) = workspace("a.png", bytes);
        let exports = tempfile::tempdir().unwrap();
        let (a, b) = (
            r#"{"id":"00000000000000aa","path":"C:\\a"}"#,
            r#"{"id":"00000000000000bb","path":"C:\\b"}"#,
        );
        // `Core` applies each session state's workspace here, on the GUI thread.
        let mut shown = crate::requests::ShownWorkspace::default();
        shown.apply(Some(Some(a)));
        let p = prepare(&job(ws.path(), exports.path(), "a.png", &sha)).unwrap();
        // A state that carries no workspace, or the same one again (a reconnect): kept.
        shown.apply(None);
        shown.apply(Some(Some(a)));
        assert_ne!(export_file(&p.token), "");
        // Another workspace: refused with what an unknown token gets.
        shown.apply(Some(Some(b)));
        logged();
        assert_eq!(export_file(&p.token), "");
        let refused = logged();
        assert_eq!(export_file("x0000000000000000"), "");
        assert_eq!(refused, logged());
        assert_eq!(
            refused,
            [("export_failed".to_string(), json!({"why": "NotFound"}))]
        );
        // So is one made before a hello with no workspace.
        let p = prepare(&job(ws.path(), exports.path(), "a.png", &sha)).unwrap();
        shown.apply(Some(None));
        assert_eq!(export_file(&p.token), "");
    }

    #[test] // spec: APP-070
    fn export_file_with_an_unknown_token_is_empty() {
        assert_eq!(export_file(""), "");
        assert_eq!(export_file("x0000000000000000"), "");
        assert_eq!(export_file("C:\\Windows\\win.ini"), "");
    }
}
