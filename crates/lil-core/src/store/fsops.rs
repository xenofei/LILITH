//! The file-write home of `lil-core` (ARCH-112, QA-024): the only file in the crate with
//! `#[allow(clippy::disallowed_methods)]`, one per function.
//!
//! These are thin, blocking wrappers. The write algorithm (hash check, pending rows, retries,
//! put-backs) is `store::write`, which calls them on blocking threads. Paths go to Windows
//! through `lil_platform::fs::long_path`, so long absolute paths work without the
//! `LongPathsEnabled` opt-in.

use std::fs::OpenOptions;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use lil_platform::fs::{LockedFile, long_path};

use super::failpoints::FailPoints;

/// Writes `bytes` to `path` atomically: the data goes to `<path>.tmp-<pid>`, is flushed to disk
/// with `sync_all`, and is then renamed over the target.
///
/// A plan-2 stub kept for this crate's unit tests' fixture files, so it exists only in test
/// builds. It replaces an existing target without any hash check, so nothing outside tests
/// may use it: workspace files go through `Store::write`.
#[cfg(test)]
#[allow(clippy::disallowed_methods)]
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp_name = path.as_os_str().to_owned();
    tmp_name.push(format!(".tmp-{}", std::process::id()));
    let tmp = std::path::PathBuf::from(tmp_name);

    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();

    if result.is_err() {
        // Best effort: do not leave the temp file behind when the write or rename failed.
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Creates `path` and any missing parents; an existing folder is fine.
#[allow(clippy::disallowed_methods)]
pub fn ensure_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(long_path(path))
}

/// Creates the folder `path`, whose parent exists; an existing file or folder there is an
/// error (`AlreadyExists`), so a new staging handle is never one that is already in use.
#[allow(clippy::disallowed_methods)]
pub fn create_dir_new(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(long_path(path))
}

/// Removes the folder `path` only if it is empty (`RemoveDirectoryW` refuses one that isn't,
/// with error 145), so no content is ever deleted (CORE-110). A link is never followed.
#[allow(clippy::disallowed_methods)]
pub fn remove_empty_dir(path: &Path) -> std::io::Result<()> {
    std::fs::remove_dir(long_path(path))
}

/// Write step 4: creates `dir\name` (never an existing file), writes `bytes` and flushes them
/// with `FlushFileBuffers` before closing. The fail point `store.write_temp` comes after the
/// create, and its error stands for the write's. On any error after the create, the file is
/// removed again.
#[allow(clippy::disallowed_methods)]
pub fn write_temp(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    fp: &FailPoints,
) -> std::io::Result<PathBuf> {
    let path = dir.join(name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(long_path(&path))?;
    let written = (|| {
        fp.hit("store.write_temp")?;
        file.write_all(bytes)?;
        lil_platform::fs::flush(&file)
    })();
    drop(file);
    if let Err(e) = written {
        let _ = std::fs::remove_file(long_path(&path));
        return Err(e);
    }
    Ok(path)
}

/// Writes `bytes` to the new file `path`, whose parent folders are made: the data goes to
/// `<parent>\<temp_name>` (flushed to disk, never an existing file) and is moved to `path`
/// without replacing anything (errors 80 and 183 when a file is there). The temp file is
/// removed again when the move fails.
pub fn write_new_file(
    path: &Path,
    temp_name: &str,
    bytes: &[u8],
    fp: &FailPoints,
) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the file has no folder"))?;
    ensure_dir(dir)?;
    let temp = write_temp(dir, temp_name, bytes, fp)?;
    if let Err(e) = move_new(&temp, path) {
        let _ = remove_file(&temp);
        return Err(e);
    }
    Ok(())
}

/// Writes `bytes` as the file `path`, directly in one of the suite's own cache folders: the
/// `.lilref` cache ([`Env::lilref_dir`], APP-021) or the diagnostics folder
/// ([`Env::diagnostics_dir`], ARCH-119). The folder is made; the data goes to a new temp file
/// beside the target (flushed to disk), which is moved to the target's name, or replaces the
/// file there (`ReplaceFileW`, its backup then removed; a sharing violation, a reader or a
/// scanner holding the file, is retried with the store's backoff). Whatever fails, the temp
/// file is removed again, and a file `ReplaceFileW` had already moved to the backup name is
/// moved back when nothing took its place; when that fails too, the backup is kept, and no
/// sweep ever removes it. Temp files of this function older than a day (a crash's leftovers)
/// are removed from the folder first, and a temp name one of them holds is skipped.
///
/// Refused with `PermissionDenied` before anything is written or made: a relative path, a
/// path with a `.` or `..` part, a path whose folder isn't one of the two (compared with
/// `folder_key`, ignoring case), and a file name Windows would read as something else: one
/// with `:` (a stream), `*?"<>|` or a control character, one ending in `.` or a space, or a
/// reserved device name (`CON`, `NUL`, `COM1`, … with any extension). So nothing is written
/// anywhere else (Appendix G).
///
/// [`Env::lilref_dir`]: lil_platform::Env::lilref_dir
/// [`Env::diagnostics_dir`]: lil_platform::Env::diagnostics_dir
pub fn write_suite_cache_file(
    env: &lil_platform::Env,
    path: &Path,
    bytes: &[u8],
) -> std::io::Result<()> {
    let (_, temp) = cache_temp(env, path, bytes)?;
    let placed = match move_new(&temp, path) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            // `.<name>.<pid>-<n>.bak`, beside the temp file.
            let backup = temp.with_extension("bak");
            let replaced = retry_sharing(|| replace(path, &temp, &backup));
            settle_replace(path, &backup, replaced, move_new)
        }
        other => other,
    };
    if placed.is_err() {
        let _ = remove_file(&temp);
    }
    placed
}

/// How many names [`write_new_suite_cache_file`] tries before it gives up: `<name>`, then
/// `<stem>-2.<ext>` and on ("until one is free"; the bound only stops a folder that refuses
/// every move with `AlreadyExists` from looping for ever).
pub const NEW_CACHE_NAMES: u32 = 1_000_000;

/// [`write_suite_cache_file`], but never replacing a file: the temp file is moved (without
/// `MOVEFILE_REPLACE_EXISTING`) to `path`, or, when a file has that name or `skip` says it
/// was handed out already, to `<stem>-2.<ext>`, `<stem>-3.<ext>` and on until a move takes;
/// no name is checked for a file before the move, so two writers never take the same one.
/// Returns the name it took (a diagnostics bundle made in the same second as another,
/// Appendix G "Diagnostics").
///
/// # Errors
/// As [`write_suite_cache_file`]; `AlreadyExists` past [`NEW_CACHE_NAMES`] names.
pub fn write_new_suite_cache_file(
    env: &lil_platform::Env,
    path: &Path,
    bytes: &[u8],
    skip: &dyn Fn(&Path) -> bool,
) -> std::io::Result<PathBuf> {
    let (dir, temp) = cache_temp(env, path, bytes)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name.as_str(), ""),
    };
    for k in 1..=NEW_CACHE_NAMES {
        let target = if k == 1 {
            path.to_path_buf()
        } else {
            dir.join(format!("{stem}-{k}{ext}"))
        };
        if skip(&target) {
            continue;
        }
        match move_new(&temp, &target) {
            Ok(()) => return Ok(target),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                let _ = remove_file(&temp);
                return Err(e);
            }
        }
    }
    let _ = remove_file(&temp);
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!(
            "a cache file's name and its {} numbered names are all taken: {}",
            NEW_CACHE_NAMES - 1,
            path.display()
        ),
    ))
}

/// Removes the file `path` of one of the suite's cache folders (the same check as
/// [`write_suite_cache_file`]): the diagnostics folder's older bundles.
///
/// # Errors
/// `PermissionDenied` for a path outside the two folders; the removal's error.
pub fn remove_suite_cache_file(env: &lil_platform::Env, path: &Path) -> std::io::Result<()> {
    check_cache_path(env, path)?;
    remove_file(path)
}

/// The folders below a workspace's local data folder that [`write_workspace_local_file`]
/// writes in: the thumbnail cache, and the pick log's thumbnails and recipes (APP-038,
/// CORE-176).
const LOCAL_WRITE_DIRS: [&[&str]; 3] = [&["thumbs"], &["picks", "thumbs"], &["picks", "recipes"]];
/// The one folder [`remove_workspace_local_file`] removes from: the thumbnail cache (P4b-R36).
const LOCAL_REMOVE_DIRS: [&[&str]; 1] = [&["thumbs"]];
/// The folders [`remove_pick_copy`] removes from: the pick log's thumbnails and recipes
/// (CORE-176).
const PICK_COPY_DIRS: [&[&str]; 2] = [&["picks", "thumbs"], &["picks", "recipes"]];

/// Writes `bytes` as the file `path` of a workspace's local data folder `local_dir`
/// (ARCH-097): only below `<local dir>\thumbs\`, `<local dir>\picks\thumbs\` or
/// `<local dir>\picks\recipes\` (APP-038, CORE-176). The folders are made; the data goes
/// to a new temp file beside the target (flushed to disk) and is moved to the target's name
/// without replacing anything. The cache is keyed by content, so a plain file already there
/// holds the same bytes and is kept: the temp file is removed and the write succeeds. Anything
/// else at that name (a link, a folder) is refused, never written through. Temp files of this
/// function older than a day are removed from the folder first.
///
/// # Errors
/// `PermissionDenied` before anything is written or made: a relative path, a path with a `.`
/// or `..` part, a path not below one of the three folders (names compared without regard to
/// case), a folder on the way that is a link or not a folder, or a file name Windows would
/// read as something else (as [`write_suite_cache_file`]); then the write's errors.
pub fn write_workspace_local_file(
    local_dir: &Path,
    path: &Path,
    bytes: &[u8],
) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let (dir, name) = check_local_path(local_dir, path, &LOCAL_WRITE_DIRS)?;
    ensure_dir(dir)?;
    // The folders made just now are checked again: none on the way may be a link.
    check_local_path(local_dir, path, &LOCAL_WRITE_DIRS)?;
    sweep_leftovers(dir);
    let mut tries = 0;
    let temp = loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let stem = format!(".{}.{}-{n}", name.to_string_lossy(), std::process::id());
        match write_temp(dir, &format!("{stem}.tmp"), bytes, &FailPoints::none()) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 1000 => {
                tries += 1;
            }
            written => break written?,
        }
    };
    match move_new(&temp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = remove_file(&temp);
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e);
            }
            let meta = std::fs::symlink_metadata(long_path(path))?;
            if meta.is_file() && !meta.file_type().is_symlink() {
                Ok(())
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!(
                        "something is there, but not as a plain file: {}",
                        path.display()
                    ),
                ))
            }
        }
    }
}

/// Sets the last-write time of the file `path` of the thumbnail cache `<local dir>\thumbs\`
/// to `when`: a cache hit counts as a touch for clean-up (APP-038, "untouched for 7 days").
/// The checks of [`remove_workspace_local_file`]; the file must be a plain file with one name
/// (a hard link planted there could reach a file outside), and it is opened for its
/// attributes only, without following a link, so no data is written.
///
/// # Errors
/// `PermissionDenied` for a path outside `<local dir>\thumbs\`, anything but a plain file, or
/// a file with more than one name; the open's or the update's error.
#[allow(clippy::disallowed_methods)]
pub fn touch_workspace_local_file(
    local_dir: &Path,
    path: &Path,
    when: std::time::SystemTime,
) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    /// `FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES`: enough to count its names and set its
    /// times, nothing else.
    const ATTRIBUTES: u32 = 0x0080 | 0x0100;
    /// `FILE_FLAG_OPEN_REPARSE_POINT`: a link is opened itself, never followed.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    check_local_path(local_dir, path, &LOCAL_REMOVE_DIRS)?;
    let meta = std::fs::symlink_metadata(long_path(path))?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("not a plain file: {}", path.display()),
        ));
    }
    let file = OpenOptions::new()
        .access_mode(ATTRIBUTES)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(long_path(path))?;
    if lil_platform::fs::link_count(&file)? > 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "a file has more than one name (a hard link): {}",
                path.display()
            ),
        ));
    }
    file.set_modified(when)
}

/// Removes the file `path` of the thumbnail cache `<local dir>\thumbs\` (P4b-R36): a hard
/// delete of a local cache file, with the checks of [`write_workspace_local_file`] restricted
/// to that one folder, as [`remove_suite_cache_file`] is to its own. A name with more than one
/// link (a hard link planted there, perhaps to a sealed file) is refused: the removal would
/// clear the read-only flag the names share.
///
/// # Errors
/// `PermissionDenied` for a path outside `<local dir>\thumbs\` (or reached through a link), a
/// folder, or a file with more than one name; the removal's error.
pub fn remove_workspace_local_file(local_dir: &Path, path: &Path) -> std::io::Result<()> {
    remove_local_file_in(local_dir, path, &LOCAL_REMOVE_DIRS)
}

/// Removes the file `path` of the pick log's copies, `<local dir>\picks\thumbs\` or
/// `<local dir>\picks\recipes\` (CORE-176: a deleted asset's copies when it leaves the trash
/// for good), with the checks of [`remove_workspace_local_file`] restricted to those two
/// folders.
///
/// # Errors
/// As [`remove_workspace_local_file`], for a path outside those two folders.
pub fn remove_pick_copy(local_dir: &Path, path: &Path) -> std::io::Result<()> {
    remove_local_file_in(local_dir, path, &PICK_COPY_DIRS)
}

/// [`remove_workspace_local_file`]'s removal, below one of `allowed`.
#[allow(clippy::disallowed_methods)]
fn remove_local_file_in(local_dir: &Path, path: &Path, allowed: &[&[&str]]) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt as _;
    /// `FILE_READ_ATTRIBUTES`: enough to count its names.
    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    /// `FILE_FLAG_OPEN_REPARSE_POINT`: a link is opened itself, never followed.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    check_local_path(local_dir, path, allowed)?;
    if std::fs::symlink_metadata(long_path(path))?.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("a folder, not a file: {}", path.display()),
        ));
    }
    let links = {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(long_path(path))?;
        lil_platform::fs::link_count(&file)?
    };
    if links > 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "a file has more than one name (a hard link); it is left as it is: {}",
                path.display()
            ),
        ));
    }
    remove_file(path)
}

/// Writes `bytes` as the new file `<ws>\.git\hooks\pre-commit`, the suite's pre-commit size
/// guard (ARCH-086; P4b-R31), and nothing else: the path is made here from `ws`, never given.
/// Create-new only: whatever is at `pre-commit` is never replaced (`AlreadyExists`). `<ws>\.git`
/// must be a folder (not a link, not the `.git` file of a linked worktree or a submodule);
/// `hooks` is made when it is missing, and must otherwise be a folder that isn't a link. The
/// data goes to a new temp file in `hooks` (flushed to disk) and is moved to `pre-commit`
/// without replacing anything; the temp file is removed again when the move fails.
///
/// # Errors
/// `PermissionDenied` before anything is written or made: a relative `ws`, or a `.git` or
/// `hooks` that is a link or not a folder; `NotFound` without `.git`; `AlreadyExists` when
/// anything is at `pre-commit`; then the write's errors.
pub fn write_git_hook_new(ws: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let refuse = |path: &Path, why: &str| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "the pre-commit hook isn't written because this {why}: {}",
                path.display()
            ),
        )
    };
    if !ws.is_absolute() {
        return Err(refuse(ws, "is a relative path"));
    }
    let git = ws.join(".git");
    let meta = std::fs::symlink_metadata(long_path(&git))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(refuse(&git, "is a link or not a folder"));
    }
    let hooks = git.join("hooks");
    match std::fs::symlink_metadata(long_path(&hooks)) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(refuse(&hooks, "is a link or not a folder"));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => create_dir_new(&hooks)?,
        Err(e) => return Err(e),
    }
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = format!(".pre-commit.{}-{n}.tmp", std::process::id());
    let temp = write_temp(&hooks, &name, bytes, &FailPoints::none())?;
    if let Err(e) = move_new(&temp, &hooks.join("pre-commit")) {
        let _ = remove_file(&temp);
        return Err(e);
    }
    Ok(())
}

/// `path`'s folder and file name when it is a file below one of `allowed` (each a folder of
/// `local_dir`, by its parts), named without `.` or `..`, with a plain file name, and reached
/// through no link: each folder on the way that exists must be a folder and not a link.
fn check_local_path<'p>(
    local_dir: &Path,
    path: &'p Path,
    allowed: &[&[&str]],
) -> std::io::Result<(&'p Path, &'p std::ffi::OsStr)> {
    use std::path::Component;
    let refuse = |why: &str| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "not a file of the workspace's local cache folders ({why}): {}",
                path.display()
            ),
        )
    };
    if !path.is_absolute() || !local_dir.is_absolute() {
        return Err(refuse("the path is relative"));
    }
    // Read from the text: `Path::components` drops a `.` in the middle.
    if path
        .to_string_lossy()
        .split(['\\', '/'])
        .any(|part| part == "." || part == "..")
    {
        return Err(refuse("its name holds `.` or `..`"));
    }
    let key = |c: Component<'_>| lil_platform::paths::upcase_name(&c.as_os_str().to_string_lossy());
    let mut base = local_dir.components();
    let mut rest = path.components();
    for want in base.by_ref() {
        match rest.next() {
            Some(got) if key(got) == key(want) => {}
            _ => return Err(refuse("it is outside the workspace's local folder")),
        }
    }
    let rest: Vec<Component<'_>> = rest.collect();
    if rest.iter().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(refuse("its name holds `.` or `..`"));
    }
    if !allowed.iter().any(|dirs| {
        rest.len() > dirs.len()
            && dirs
                .iter()
                .zip(&rest)
                .all(|(want, got)| key(*got) == lil_platform::paths::upcase_name(want))
    }) {
        return Err(refuse("it is not below one of its cache folders"));
    }
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(refuse("it names no file"));
    };
    if let Some(why) = name
        .to_str()
        .map_or(Some("its name is not Unicode"), odd_file_name)
    {
        return Err(refuse(why));
    }
    // Every folder from the cache folder down: a link would lead the write elsewhere.
    let mut at = local_dir.to_path_buf();
    for part in &rest[..rest.len() - 1] {
        at.push(part.as_os_str());
        match std::fs::symlink_metadata(long_path(&at)) {
            Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                return Err(refuse("a folder on its way is a link or not a folder"));
            }
            Ok(_) => {}
            // Not made yet: the write makes it, then checks again.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok((dir, name))
}

/// The checks of [`write_suite_cache_file`], then `bytes` in a new temp file beside `path`
/// (the folder made, a day's leftovers swept first): the folder and the temp file.
fn cache_temp<'p>(
    env: &lil_platform::Env,
    path: &'p Path,
    bytes: &[u8],
) -> std::io::Result<(&'p Path, PathBuf)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    /// How many taken temp names are skipped before the write gives up.
    const TRIES: u32 = 1000;
    let (dir, name) = check_cache_path(env, path)?;
    ensure_dir(dir)?;
    sweep_leftovers(dir);
    let mut tries = 0;
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let stem = format!(".{}.{}-{n}", name.to_string_lossy(), std::process::id());
        match write_temp(dir, &format!("{stem}.tmp"), bytes, &FailPoints::none()) {
            // A crashed core's leftover under a pid Windows gave this process again.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < TRIES => {
                tries += 1;
            }
            written => return Ok((dir, written?)),
        }
    }
}

/// Runs `f` again while it fails with a sharing violation, with the store's backoff
/// ([`super::write::RETRY_FIRST`] doubling to [`super::write::RETRY_CAP`], for
/// [`super::write::RETRY_BUDGET`] in all); on a blocking thread, since it sleeps.
fn retry_sharing(mut f: impl FnMut() -> std::io::Result<()>) -> std::io::Result<()> {
    use super::write::{RETRY_BUDGET, RETRY_CAP, RETRY_FIRST};
    let start = std::time::Instant::now();
    let mut pause = RETRY_FIRST;
    loop {
        match f() {
            Err(e)
                if lil_platform::fs::classify(&e)
                    == lil_platform::fs::RetryClass::SharingViolation
                    && start.elapsed() < RETRY_BUDGET =>
            {
                std::thread::sleep(pause.min(RETRY_BUDGET.saturating_sub(start.elapsed())));
                pause = (pause * 2).min(RETRY_CAP);
            }
            other => return other,
        }
    }
}

/// `path`'s folder and file name, when it is a file directly in the `.lilref` cache or the
/// diagnostics folder with a name Windows reads as a plain file ([`write_suite_cache_file`]).
fn check_cache_path<'p>(
    env: &lil_platform::Env,
    path: &'p Path,
) -> std::io::Result<(&'p Path, &'p std::ffi::OsStr)> {
    let refuse = |why: &str| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "not a file of the suite's .lilref or diagnostics folder ({why}): {}",
                path.display()
            ),
        )
    };
    if !path.is_absolute() {
        return Err(refuse("the path is relative"));
    }
    // Read from the text: `Path::components` drops a `.` in the middle.
    if path
        .to_string_lossy()
        .split(['\\', '/'])
        .any(|part| part == "." || part == "..")
    {
        return Err(refuse("its name holds `.` or `..`"));
    }
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(refuse("it names no file"));
    };
    if let Some(why) = name
        .to_str()
        .map_or(Some("its name is not Unicode"), odd_file_name)
    {
        return Err(refuse(why));
    }
    let key = lil_platform::paths::folder_key(dir);
    if ![env.lilref_dir(), env.diagnostics_dir()]
        .iter()
        .any(|allowed| lil_platform::paths::folder_key(allowed) == key)
    {
        return Err(refuse("its folder is another one"));
    }
    Ok((dir, name))
}

/// The newest `max` bytes of `path` (all of it when it is shorter), cut so they start at a
/// line: the diagnostics bundle's logs (Appendix G "Diagnostics"). `File::open` shares
/// reading, writing and deleting, so a process still writing the file goes on.
pub fn read_tail(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    let mut file = std::fs::File::open(long_path(path))?;
    let len = file.metadata()?.len();
    if len <= max {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        return Ok(bytes);
    }
    // One byte more, to see whether the tail already starts at a line.
    let from = len - max - 1;
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    let cut = bytes
        .iter()
        .position(|b| *b == b'\n')
        .map_or(bytes.len(), |nl| nl + 1);
    bytes.drain(..cut);
    Ok(bytes)
}

/// After `ReplaceFileW` of `path` with `backup` gave `replaced`: the backup (the old file) is
/// removed only once the new file is in place. When the replace failed halfway (the old file
/// already at the backup name, nothing at `path`), `restore` moves it back; if that fails too,
/// the backup is kept, the only copy of the old file.
fn settle_replace(
    path: &Path,
    backup: &Path,
    replaced: std::io::Result<()>,
    restore: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    match &replaced {
        Ok(()) => {
            let _ = remove_file(backup);
        }
        Err(first) if !path.exists() && backup.exists() => {
            if let Err(e) = restore(backup, path) {
                tracing::warn!(answered = true, backup = %backup.display(), error = %e, "the old file could not be put back; it is kept at its backup name");
                let kept = backup.file_name().unwrap_or_default().to_string_lossy();
                return Err(std::io::Error::new(
                    first.kind(),
                    format!(
                        "{first}; the old file could not be put back ({e}) and is kept as {kept}"
                    ),
                ));
            }
        }
        Err(_) => {}
    }
    replaced
}

/// Why `name` can't be a file name [`write_suite_cache_file`] writes, if it can't.
fn odd_file_name(name: &str) -> Option<&'static str> {
    const RESERVED: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Some("its name holds a character Windows reads otherwise");
    }
    if name.ends_with(['.', ' ']) {
        return Some("its name ends in `.` or a space");
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    // `COM0`–`COM9` and `LPT0`–`LPT9`, and the superscript `COM¹`–`COM³` and `LPT¹`–`LPT³`.
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            let mut digits = n.chars();
            matches!(
                (digits.next(), digits.next()),
                (Some('0'..='9' | '\u{B9}' | '\u{B2}' | '\u{B3}'), None)
            )
        })
    };
    if RESERVED.contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        return Some("its name is a reserved device name");
    }
    None
}

/// Whether `name` is one of [`write_suite_cache_file`]'s temp or backup names:
/// `.<name>.<pid>-<n>.tmp` or `.bak`, with `<pid>` and `<n>` decimal.
fn own_leftover(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix('.')
        .and_then(|n| n.strip_suffix(".tmp").or_else(|| n.strip_suffix(".bak")))
    else {
        return false;
    };
    let Some((target, counter)) = rest.rsplit_once('.') else {
        return false;
    };
    let decimal = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    !target.is_empty()
        && counter
            .split_once('-')
            .is_some_and(|(pid, n)| decimal(pid) && decimal(n))
}

/// Removes [`write_suite_cache_file`]'s temp files ([`own_leftover`], `.tmp`) older than a day
/// from `dir`: what a crash between writing and moving left. A backup (`.bak`) is never
/// removed: one is left only when a failed replace couldn't put the old file back, and its
/// mtime is the old file's, so its age says nothing.
#[allow(clippy::disallowed_methods)]
fn sweep_leftovers(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !own_leftover(&name) || !name.ends_with(".tmp") {
            continue;
        }
        if is_day_old_file(&entry) {
            let _ = remove_file(&entry.path());
        }
    }
}

/// Whether `entry` is a plain file (no folder, no link) last written more than a day ago; a
/// time in the future isn't.
fn is_day_old_file(entry: &std::fs::DirEntry) -> bool {
    const DAY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
    entry
        .metadata()
        .ok()
        .filter(std::fs::Metadata::is_file)
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > DAY)
}

/// Removes from `dir`, a folder you picked for a diagnostics bundle, what a save cut short left
/// there: only plain files with exactly the name of a zip's temp file
/// (`.<name>.zip.lil-tmp-<pid>-<n>`), whose process no longer runs and whose last write is more
/// than a day ago. The day is for a folder other PCs write to, whose process ids say nothing here.
///
/// In a workspace it removes nothing: a temp file there can hold the only copy of finished work,
/// and recovery, which compares it first, decides about it at the next open. A folder that can't
/// be read, or a file that can't be removed, is left as it is.
pub fn sweep_dead_temps(dir: &Path) {
    // Resolved, so that a link or a mapped drive into a workspace is seen as in it.
    let Ok(dir) = std::fs::canonicalize(long_path(dir)) else {
        return;
    };
    let in_workspace = |d: &Path| lil_platform::names::workspace_file_in(d).is_some();
    if dir.ancestors().any(in_workspace) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let dead = entry
            .file_name()
            .to_str()
            .is_some_and(super::write::is_dead_zip_temp);
        if dead && is_day_old_file(&entry) {
            let _ = super::write::remove_temp(&entry.path());
        }
    }
}

/// A new file written in pieces (an engine output streamed into a staging handle or a job
/// cache, Appendix F "ComfyUI client"): [`create_streamed`] creates it (never an existing
/// file), [`StreamedFile::write`] appends, [`StreamedFile::finish`] flushes it with
/// `FlushFileBuffers` and closes it. One dropped before it is finished is removed again.
#[derive(Debug)]
pub struct StreamedFile {
    file: Option<std::fs::File>,
    path: PathBuf,
}

/// Creates `path` for [`StreamedFile`]; an existing file there is an error (`AlreadyExists`).
#[allow(clippy::disallowed_methods)]
pub fn create_streamed(path: &Path) -> std::io::Result<StreamedFile> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(long_path(path))?;
    Ok(StreamedFile {
        file: Some(file),
        path: path.to_path_buf(),
    })
}

impl StreamedFile {
    /// Appends `bytes`.
    ///
    /// # Errors
    /// The write's.
    pub fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        match &mut self.file {
            Some(file) => file.write_all(bytes),
            None => Err(std::io::Error::other("the file is finished")),
        }
    }

    /// Flushes the file to disk and closes it; it stays.
    ///
    /// # Errors
    /// The flush's (the file is then removed).
    #[allow(clippy::disallowed_methods)]
    pub fn finish(mut self) -> std::io::Result<PathBuf> {
        let file = self
            .file
            .take()
            .ok_or_else(|| std::io::Error::other("the file is finished"))?;
        let flushed = lil_platform::fs::flush(&file);
        drop(file);
        if let Err(e) = flushed {
            let _ = std::fs::remove_file(long_path(&self.path));
            return Err(e);
        }
        Ok(std::mem::take(&mut self.path))
    }
}

impl Drop for StreamedFile {
    #[allow(clippy::disallowed_methods)]
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            drop(file);
            let _ = std::fs::remove_file(long_path(&self.path));
        }
    }
}

/// Removes `file`, a copy the core itself just staged directly in `dir` (an engine output
/// streamed or copied there) that failed its check, so no unverified copy is left: a temp
/// clean-up (CORE-110). Anything not directly in `dir` is refused (`PermissionDenied`).
pub fn discard_unverified(dir: &Path, file: &Path) -> std::io::Result<()> {
    if file.parent() != Some(dir) || file.file_name().is_none() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "not a staged copy in the staging folder: {}\nthe staging folder: {}",
                file.display(),
                dir.display()
            ),
        ));
    }
    remove_file(file)
}

/// `ReplaceFileW(target, temp, backup)` without a write-through flag (see `lil_platform::fs`).
#[allow(clippy::disallowed_methods)]
pub fn replace(target: &Path, temp: &Path, backup: &Path) -> std::io::Result<()> {
    lil_platform::fs::replace_file(target, temp, backup)
}

/// `MoveFileExW(MOVEFILE_WRITE_THROUGH)`: the only move. An existing `to` is never replaced
/// (errors 80 and 183); there is no replace-existing variant.
#[allow(clippy::disallowed_methods)]
pub fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    lil_platform::fs::move_new(from, to)
}

/// [`move_new`] of a file its writer didn't flush (SQLite's `VACUUM INTO`): its data reaches the
/// disk first, so `to` is only ever a whole file.
#[allow(clippy::disallowed_methods)]
pub fn move_new_flushed(from: &Path, to: &Path) -> std::io::Result<()> {
    let file = OpenOptions::new().write(true).open(long_path(from))?;
    lil_platform::fs::flush(&file)?;
    drop(file);
    move_new(from, to)
}

/// Deletes a file, clearing `FILE_ATTRIBUTE_READONLY` first (`DeleteFile` fails with
/// `ERROR_ACCESS_DENIED` on a read-only file).
#[allow(clippy::disallowed_methods)]
pub fn remove_file(path: &Path) -> std::io::Result<()> {
    clear_readonly(path)?;
    std::fs::remove_file(long_path(path))
}

/// Deletes `file`, a ComfyUI-side copy of an output or an upload (Appendix F "ComfyUI
/// client"), through [`remove_file`]. It is refused (`PermissionDenied`) unless `file` is a
/// file (or a link, which is removed, never followed) below `<root>\output` or `<root>\input`,
/// named without `.` or `..` and reached through no link or junction below that folder, so a
/// clean-up can never delete anything else. Names compare case-insensitively, as Windows does.
pub fn remove_engine_file(root: &Path, file: &Path) -> std::io::Result<()> {
    check_engine_file(root, file)?;
    remove_file(file)
}

/// Why `file` is not one [`remove_engine_file`] may delete.
fn check_engine_file(root: &Path, file: &Path) -> std::io::Result<()> {
    use std::path::Component;
    let refuse = |why: &str| {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!(
                "not a ComfyUI output or upload ({why}): {}\nComfyUI's folder: {}",
                file.display(),
                root.display()
            ),
        ))
    };
    let key = |c: Component<'_>| c.as_os_str().to_string_lossy().to_lowercase();
    let mut base = root.components();
    let mut rest = file.components();
    for want in base.by_ref() {
        match rest.next() {
            Some(got) if key(got) == key(want) => {}
            _ => return refuse("it is outside the ComfyUI folder"),
        }
    }
    let rest: Vec<Component<'_>> = rest.collect();
    if rest.iter().any(|c| !matches!(c, Component::Normal(_))) {
        return refuse("its name holds `.` or `..`");
    }
    let Some((first, below)) = rest.split_first() else {
        return refuse("it is the ComfyUI folder itself");
    };
    if !matches!(key(*first).as_str(), "output" | "input") || below.is_empty() {
        return refuse(r"only files below output\ and input\ are removed");
    }
    let mut at = root.join(first.as_os_str());
    for (i, part) in below.iter().enumerate() {
        at.push(part.as_os_str());
        let meta = std::fs::symlink_metadata(long_path(&at))?;
        let last = i + 1 == below.len();
        if !last && (meta.file_type().is_symlink() || !meta.is_dir()) {
            return refuse("a folder on its way is a link or not a folder");
        }
        if last && meta.is_dir() {
            return refuse("it is a folder");
        }
    }
    Ok(())
}

/// Deletes a folder tree, clearing `FILE_ATTRIBUTE_READONLY` on every file and folder in it
/// first. Links (symbolic links, junctions) are removed, never followed.
#[allow(clippy::disallowed_methods)]
pub fn remove_dir_all(path: &Path) -> std::io::Result<()> {
    fn clear(path: &Path) -> std::io::Result<()> {
        clear_readonly(path)?;
        let meta = std::fs::symlink_metadata(long_path(path))?;
        if meta.is_dir() && !meta.file_type().is_symlink() {
            for entry in std::fs::read_dir(long_path(path))? {
                clear(&path.join(entry?.file_name()))?;
            }
        }
        Ok(())
    }
    clear(path)?;
    std::fs::remove_dir_all(long_path(path))
}

/// Clears `FILE_ATTRIBUTE_READONLY` (nothing when it is clear); a missing path is left to the
/// call that follows to report.
#[allow(clippy::disallowed_methods)]
fn clear_readonly(path: &Path) -> std::io::Result<()> {
    match lil_platform::fs::set_readonly(path, false) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Opens `path` with no sharing (`lil_platform::fs::open_exclusive`), lets `decide` read it
/// through that handle, and deletes it through the same handle when `decide` says so; returns
/// whether it was deleted. Nobody else can open the file between the read and the delete, and
/// an existing handle on it (a writer still holding it) makes the open fail with error 32.
#[allow(clippy::disallowed_methods)]
pub fn remove_if(
    path: &Path,
    decide: &dyn Fn(&std::fs::File) -> std::io::Result<bool>,
) -> std::io::Result<bool> {
    let held = lil_platform::fs::open_exclusive(path)?;
    if decide(held.file())? {
        held.delete()?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Opens the existing file `path` for reading with `FILE_SHARE_READ` only
/// (`lil_platform::fs::open_shared`): while the handle is held nobody can write to the file,
/// rename it or delete it. The pinned backup tool's check holds one from the hash until restic
/// has started (`backup::pin`).
#[allow(clippy::disallowed_methods)]
pub fn open_read_denying_writes(path: &Path) -> std::io::Result<std::fs::File> {
    lil_platform::fs::open_shared(path, lil_platform::fs::Share::Read)
}

/// Sets or clears `FILE_ATTRIBUTE_READONLY`.
#[allow(clippy::disallowed_methods)]
pub fn set_readonly(path: &Path, on: bool) -> std::io::Result<()> {
    lil_platform::fs::set_readonly(path, on)
}

/// `CopyFile2(COPY_FILE_FAIL_IF_EXISTS)`: never overwrites `to`.
#[allow(clippy::disallowed_methods)]
pub fn copy_new(from: &Path, to: &Path) -> std::io::Result<u64> {
    lil_platform::fs::copy_new(from, to)
}

/// [`copy_new`] of the log `from` while holding its append lock ([`append_locked`],
/// [`append_line_locked`]), so the copy never holds half of a line another process is
/// appending. The lock is polled with the store's backoff for [`super::write::RETRY_BUDGET`];
/// on a blocking thread, since it sleeps. `from` is never made: a missing one is `NotFound`.
/// `on_held` runs each time the lock is found held, before the wait (a test's barrier).
///
/// # Errors
/// `WouldBlock` when the lock stayed held past the budget; then the open's or the copy's error.
#[allow(clippy::disallowed_methods)]
pub fn copy_new_locked(from: &Path, to: &Path, on_held: &dyn Fn()) -> std::io::Result<u64> {
    use super::write::{RETRY_BUDGET, RETRY_CAP, RETRY_FIRST};
    let file = OpenOptions::new().read(true).open(long_path(from))?;
    let start = std::time::Instant::now();
    let mut pause = RETRY_FIRST;
    loop {
        if let Some(lock) = lil_platform::fs::try_lock_append(&file)? {
            let copied = lil_platform::fs::copy_new(from, to);
            drop(lock);
            return copied;
        }
        on_held();
        if start.elapsed() >= RETRY_BUDGET {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "the log's append lock stayed held past the retry budget",
            ));
        }
        std::thread::sleep(pause.min(RETRY_BUDGET.saturating_sub(start.elapsed())));
        pause = (pause * 2).min(RETRY_CAP);
    }
}

/// Sets a damaged or foreign-version `telemetry.db`, or a damaged `diagnostics.db`, aside: it
/// and its `-wal`, `-shm` and `-journal` files are renamed to `<name>.damaged-<utc>`
/// (`lil_platform::sqlite_files::set_aside`), and nothing is deleted or replaced. For the
/// disposable `telemetry.db` (CORE-004) and for `diagnostics.db` (QA-105) only: a `state.db` is set
/// aside by `lil doctor` alone, after a yes.
#[allow(clippy::disallowed_methods)]
pub fn set_aside_db(db: &Path, utc: &str) -> std::io::Result<Vec<PathBuf>> {
    lil_platform::sqlite_files::set_aside(db, utc)
}

/// Opens or creates the lock file `path` and takes its exclusive lock; `None` at once when
/// another handle holds it (`core.lock`, ARCH-028).
#[allow(clippy::disallowed_methods)]
pub fn lock_exclusive(path: &Path) -> std::io::Result<Option<LockedFile>> {
    lil_platform::fs::try_lock_exclusive(path)
}

/// Appends one line to the log `path` (created if missing) under the append lock
/// (`try_lock_append`, ARCH-081). `None` at once when another holder has the lock: the caller
/// polls under its retry budget. With the lock held the file is read, a torn last line is
/// closed with `\n`, `make_line` gets the text as it then is (so the seq comes from what is
/// really there), and the line goes out in one `write_all`, then is flushed before the lock is
/// released: it is on the disk before the caller removes the row that protects it. Windows
/// flushes a handle with append access alone. Returns the line.
///
/// # Errors
/// The open's, the read's, the write's or the flush's error; after a flush that failed the line
/// may be in the log.
#[allow(clippy::disallowed_methods)]
pub fn append_locked(
    path: &Path,
    make_line: &dyn Fn(&str) -> String,
) -> std::io::Result<Option<String>> {
    let file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(long_path(path))?;
    let Some(lock) = lil_platform::fs::try_lock_append(&file)? else {
        return Ok(None);
    };
    let mut raw = Vec::new();
    (&file).seek(SeekFrom::Start(0))?;
    (&file).read_to_end(&mut raw)?;
    let mut text = String::from_utf8_lossy(&raw).into_owned();
    let mut out = String::new();
    if !text.is_empty() && !text.ends_with('\n') {
        out.push('\n');
        text.push('\n');
    }
    let line = make_line(&text);
    out.push_str(&line);
    (&file).write_all(out.as_bytes())?;
    lil_platform::fs::flush(&file)?;
    drop(lock);
    Ok(Some(line))
}

/// Appends `line` (one whole line, ending in `\n`) to the log `path` (created if missing)
/// under the append lock of [`append_locked`], for a log whose lines need nothing from the
/// text before them (the pick log, CORE-176). Only the file's last byte is read: when it isn't
/// `\n` (a torn last line), a `\n` goes before the line. The line goes out in one `write_all`.
/// `false` at once when another holder has the lock: the caller polls under its retry budget.
/// Only a plain file with one name is written, as [`touch_workspace_local_file`] touches: a
/// link or a second name planted at `path` could reach a file elsewhere. A missing file is
/// made.
///
/// # Errors
/// `PermissionDenied`, before anything is written, for anything at `path` but a plain file
/// (a link, a folder) or a file with more than one name (a hard link); then the open's, the
/// read's or the write's error.
#[allow(clippy::disallowed_methods)]
pub fn append_line_locked(path: &Path, line: &str) -> std::io::Result<bool> {
    use std::os::windows::fs::{MetadataExt as _, OpenOptionsExt as _};
    /// `FILE_FLAG_OPEN_REPARSE_POINT`: a link is opened itself, never followed.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    /// `FILE_ATTRIBUTE_REPARSE_POINT`.
    const REPARSE_POINT: u32 = 0x0400;
    let refused = |why: &str| {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            format!("the file {why}: {}", path.display()),
        )
    };
    match std::fs::symlink_metadata(long_path(path)) {
        Ok(meta) if !meta.is_file() || meta.file_type().is_symlink() => {
            return Err(refused("is not a plain file"));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(long_path(path))?;
    // Again on the open file: a link or a name may have been planted since the check.
    let meta = file.metadata()?;
    if meta.file_attributes() & REPARSE_POINT != 0 {
        return Err(refused("is not a plain file"));
    }
    if lil_platform::fs::link_count(&file)? > 1 {
        return Err(refused("has more than one name (a hard link)"));
    }
    let Some(lock) = lil_platform::fs::try_lock_append(&file)? else {
        return Ok(false);
    };
    let len = file.metadata()?.len();
    let mut out = Vec::with_capacity(line.len() + 1);
    if len > 0 {
        let mut last = [0_u8; 1];
        (&file).seek(SeekFrom::Start(len - 1))?;
        (&file).read_exact(&mut last)?;
        if last[0] != b'\n' {
            out.push(b'\n');
        }
    }
    out.extend_from_slice(line.as_bytes());
    (&file).write_all(&out)?;
    drop(lock);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cache writer's retry, deterministically: a sharing violation (32, 33 or 1224) is tried
    /// again until the call works; any other error ends it at once.
    #[test] // spec: APP-021, ARCH-074
    fn a_sharing_violation_is_retried_and_nothing_else_is() {
        let mut errors = vec![32, 33, 1224].into_iter();
        let mut calls = 0;
        let done = retry_sharing(|| {
            calls += 1;
            errors
                .next()
                .map_or(Ok(()), |code| Err(std::io::Error::from_raw_os_error(code)))
        });
        assert!(done.is_ok(), "{done:?}");
        assert_eq!(calls, 4, "three violations, then the call that worked");
        let mut calls = 0;
        let denied = retry_sharing(|| {
            calls += 1;
            Err(std::io::Error::from_raw_os_error(5))
        });
        assert_eq!(denied.unwrap_err().raw_os_error(), Some(5));
        assert_eq!(calls, 1, "access denied is no sharing violation");
    }

    /// The old file at the backup name is removed only once the new file is in place; a failed
    /// replace puts it back, and when that fails too it is kept.
    #[test] // spec: APP-021, ARCH-119
    #[allow(clippy::disallowed_methods)] // plants the old file at its backup name
    fn a_failed_restore_keeps_the_old_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (path, backup) = (
            dir.path().join("a.lilref"),
            dir.path().join(".a.lilref.1-1.bak"),
        );
        let failed = || Err(std::io::Error::other("replace failed"));
        let cannot = |_: &Path, _: &Path| Err(std::io::Error::other("restore failed"));

        // The restore fails: the backup stays, the only copy.
        std::fs::write(&backup, b"old").unwrap();
        assert!(settle_replace(&path, &backup, failed(), cannot).is_err());
        assert_eq!(std::fs::read(&backup).unwrap(), b"old");
        assert!(!path.exists());
        // A rename keeps the old file's mtime, so the backup can look days old: the sweep of
        // the next write keeps it all the same.
        let two_days_ago =
            std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 24 * 60 * 60);
        std::fs::File::options()
            .write(true)
            .open(&backup)
            .unwrap()
            .set_modified(two_days_ago)
            .unwrap();
        sweep_leftovers(dir.path());
        assert_eq!(std::fs::read(&backup).unwrap(), b"old", "never swept");
        std::fs::remove_file(&backup).unwrap();
        std::fs::write(&backup, b"old").unwrap();
        assert!(settle_replace(&path, &backup, failed(), cannot).is_err());

        // The restore works: the old file is back at its name.
        assert!(settle_replace(&path, &backup, failed(), move_new).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert!(!backup.exists());

        // The new file is in place: the backup goes.
        std::fs::write(&backup, b"old").unwrap();
        settle_replace(&path, &backup, Ok(()), cannot).unwrap();
        assert!(!backup.exists());
    }

    #[test] // spec: APP-021, ARCH-119
    fn only_the_writers_own_leftovers_are_swept() {
        for own in [
            ".a.lilref.12-3.tmp",
            ".a.lilref.12-3.bak",
            ".bundle.zip.1-99.tmp",
        ] {
            assert!(own_leftover(own), "{own}");
        }
        for other in [
            ".a.tmp",
            ".a.lilref.tmp",
            ".a.lilref.12-x.tmp",
            ".a.lilref.12.tmp",
            "..1-2.tmp",
            "a.lilref.1-2.tmp",
            ".a.lilref.1-2.txt",
            ".task12-temp.tmp",
        ] {
            assert!(!own_leftover(other), "{other}");
        }
    }

    #[test] // spec: ARCH-112
    fn ensure_dir_creates_nested_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("a").join("b c");
        ensure_dir(&nested).expect("first call");
        ensure_dir(&nested).expect("an existing folder is fine");
        assert!(nested.is_dir());
    }

    #[test]
    fn atomic_write_replaces_contents() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("data.txt");

        write_file_atomic(&target, b"a").expect("first write");
        write_file_atomic(&target, b"b").expect("second write");

        assert_eq!(std::fs::read(&target).expect("read back"), b"b");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
    }

    #[test] // spec: ARCH-074, QA-011
    fn write_temp_never_reuses_a_name_and_cleans_up_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let fp = FailPoints::none();
        let temp = write_temp(dir.path(), ".a.lil-tmp-1-1", b"x", &fp).unwrap();
        assert_eq!(std::fs::read(&temp).unwrap(), b"x");
        let again = write_temp(dir.path(), ".a.lil-tmp-1-1", b"y", &fp).unwrap_err();
        assert_eq!(again.raw_os_error(), Some(80), "{again:?}");
        assert_eq!(std::fs::read(&temp).unwrap(), b"x");

        let full = FailPoints::parse("store.write_temp=disk_full").unwrap();
        let err = write_temp(dir.path(), ".a.lil-tmp-1-3", b"z", &full).unwrap_err();
        assert_eq!(err.raw_os_error(), Some(112));
        assert!(!dir.path().join(".a.lil-tmp-1-3").exists());
    }

    #[test] // spec: ARCH-074
    fn move_new_never_replaces_and_remove_clears_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let fp = FailPoints::none();
        let a = write_temp(dir.path(), "a", b"a", &fp).unwrap();
        let b = write_temp(dir.path(), "b", b"b", &fp).unwrap();
        let err = move_new(&a, &b).unwrap_err();
        assert!(matches!(err.raw_os_error(), Some(80 | 183)), "{err:?}");
        assert_eq!(std::fs::read(&b).unwrap(), b"b");
        set_readonly(&b, true).unwrap();
        remove_file(&b).unwrap();
        assert!(!b.exists());

        let tree = dir.path().join("t");
        ensure_dir(&tree.join("sub")).unwrap();
        let sealed = write_temp(&tree.join("sub"), "x.png", b"x", &fp).unwrap();
        set_readonly(&sealed, true).unwrap();
        set_readonly(&tree.join("sub"), true).unwrap();
        remove_dir_all(&tree).unwrap();
        assert!(!tree.exists());
    }

    #[test] // spec: ARCH-086
    fn the_git_hook_is_written_create_new_and_only_into_a_real_git_folder() {
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        ensure_dir(&ws).unwrap();
        let hook = ws.join(".git").join("hooks").join("pre-commit");
        let err = write_git_hook_new(&ws, b"one").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
        // A `.git` file (a linked worktree's) is refused, and nothing is made.
        write_new_file(
            &ws.join(".git"),
            "git.tmp",
            b"gitdir: x",
            &FailPoints::none(),
        )
        .unwrap();
        let err = write_git_hook_new(&ws, b"one").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
        remove_file(&ws.join(".git")).unwrap();
        // `hooks` is made when missing; the hook is never replaced.
        ensure_dir(&ws.join(".git")).unwrap();
        write_git_hook_new(&ws, b"one").unwrap();
        assert_eq!(std::fs::read(&hook).unwrap(), b"one");
        let err = write_git_hook_new(&ws, b"two").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists, "{err}");
        assert_eq!(std::fs::read(&hook).unwrap(), b"one");
        let left: Vec<_> = std::fs::read_dir(hook.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["pre-commit"], "no temp file is left");
        let err = write_git_hook_new(Path::new(r"relative\ws"), b"one").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
    }

    #[test] // spec: ARCH-074
    fn remove_if_deletes_only_what_it_decided_on() {
        let dir = tempfile::tempdir().unwrap();
        let fp = FailPoints::none();
        let path = write_temp(dir.path(), ".a.lil-bak-1-1", b"old", &fp).unwrap();
        let read = |f: &std::fs::File| {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut &*f, &mut s)?;
            Ok::<_, std::io::Error>(s)
        };
        assert!(!remove_if(&path, &|f| Ok(read(f)? == "other")).unwrap());
        assert!(path.exists());
        assert!(remove_if(&path, &|f| Ok(read(f)? == "old")).unwrap());
        assert!(!path.exists());
        let gone = remove_if(&path, &|_| Ok(true)).unwrap_err();
        assert_eq!(gone.kind(), std::io::ErrorKind::NotFound);
    }

    #[test] // spec: ARCH-081
    fn append_locked_closes_a_torn_line() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("jobs.jsonl");
        let fp = FailPoints::none();
        let torn = write_temp(dir.path(), "jobs.jsonl", b"{\"a\":1}\n{\"b\"", &fp).unwrap();
        assert_eq!(torn, log);
        let seen = std::sync::Mutex::new(String::new());
        let line = append_locked(&log, &|text| {
            *seen.lock().unwrap() = text.to_string();
            "{\"c\":3}\n".to_string()
        })
        .unwrap()
        .unwrap();
        assert_eq!(line, "{\"c\":3}\n");
        assert_eq!(*seen.lock().unwrap(), "{\"a\":1}\n{\"b\"\n");
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "{\"a\":1}\n{\"b\"\n{\"c\":3}\n"
        );
    }

    /// The pick log's append keeps the earlier content byte for byte, even when it isn't valid
    /// UTF-8, closes a torn last line, and leaves a whole one as it is. (The one-byte read
    /// itself is checked by review, not by this test.)
    #[test] // spec: ARCH-081, CORE-176
    fn append_line_locked_closes_a_torn_line_reading_only_the_last_byte() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("picks.jsonl");
        let fp = FailPoints::none();
        let mut before = vec![0xff_u8, 0xfe, 0x80, b'\n'];
        before.extend(std::iter::repeat_n(0xc3_u8, 1 << 20));
        before.extend_from_slice(b"{\"torn\"");
        write_temp(dir.path(), "picks.jsonl", &before, &fp).unwrap();
        assert!(append_line_locked(&log, "{\"a\":1}\n").unwrap());
        assert!(append_line_locked(&log, "{\"b\":2}\n").unwrap());
        let mut want = before.clone();
        want.extend_from_slice(b"\n{\"a\":1}\n{\"b\":2}\n");
        assert_eq!(std::fs::read(&log).unwrap(), want);
        // A missing log is made.
        let fresh = dir.path().join("new.jsonl");
        assert!(append_line_locked(&fresh, "{\"c\":3}\n").unwrap());
        assert_eq!(std::fs::read(&fresh).unwrap(), b"{\"c\":3}\n");
    }

    /// A hard link planted at the log's name is refused: the file its other name holds keeps
    /// its bytes. A folder there is refused too.
    #[test] // spec: CORE-176
    #[allow(clippy::disallowed_methods)] // plants the link and the folder
    fn append_line_locked_refuses_a_hard_link_or_a_folder_at_the_log_name() {
        let dir = tempfile::tempdir().unwrap();
        let fp = FailPoints::none();
        write_temp(dir.path(), "candidate.txt", b"a candidate", &fp).unwrap();
        let other = dir.path().join("candidate.txt");
        let log = dir.path().join("picks.jsonl");
        std::fs::hard_link(&other, &log).unwrap();
        let err = append_line_locked(&log, "{\"a\":1}\n").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
        assert_eq!(std::fs::read(&other).unwrap(), b"a candidate");
        let folder = dir.path().join("folder.jsonl");
        std::fs::create_dir(&folder).unwrap();
        let err = append_line_locked(&folder, "{\"a\":1}\n").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
    }
}
