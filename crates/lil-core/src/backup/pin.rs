//! The pinned backup tool (OPS-049; Appendix L "The pinned tool"): the pin compiled into the
//! core from `tools/pins/restic.toml`, and the check every restic start makes against it.
//!
//! Before each restic start, [`hold`]:
//! - refuses a symbolic link or a junction (a name-surrogate reparse point; other reparse
//!   points, a cloud or deduplicated file, are not links) at restic.exe itself and at every folder from
//!   the tools root down to it: the nearest folder above it named `tools` (`<install>\tools\`,
//!   `build\tools\`), or with none its own folder. Folders above the tools root may be links
//!   (a checkout under a junction);
//! - opens restic.exe for reading with `FILE_SHARE_READ` only, so while its handle is held
//!   Windows refuses any write to the file, rename or delete, and a rename of a folder it is in;
//! - requires the handle's final path (`GetFinalPathNameByHandleW`) to be the file's canonical
//!   path, the path restic is then started by, so no link on the way is followed at the start;
//! - compares the file's SHA-256, read through that handle on every start, with the pin's
//!   `exe_sha256`.
//!
//! The runner keeps the handle until restic has started ([`crate::backup::restic::Restic`]), so
//! the file that runs is the file that was checked. A missing file, one reached through a link,
//! one that doesn't match, and one that can't be opened or read (another program may hold it)
//! are never run: the runner ends the call as a failure in [`MISSING`]'s, [`LINKED`]'s,
//! [`MISMATCH`]'s or [`UNREADABLE`]'s words, and `lil doctor`'s `backup.restic` line uses the
//! same check ([`check`]). Both read the file, so they run on a blocking thread, as every
//! restic call does.
//!
//! On a test channel only, `LIL_TEST_RESTIC_PIN` replaces the expected hash, as
//! `LIL_TEST_RESTIC_EXE` replaces the exe (`CoreConfig::for_env`), so a test core can pin the
//! stand-in restic.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

/// `tools/pins/restic.toml`, as this build was made with it.
const PIN_TOML: &str = include_str!("../../../../tools/pins/restic.toml");

/// What the core checks restic.exe against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    /// restic's version, as `lil doctor` names it (`"0.20.0"`).
    pub version: String,
    /// The SHA-256 of restic.exe, lowercase hex.
    pub exe_sha256: String,
}

impl Pin {
    /// The pin this build was made with.
    pub fn compiled() -> Pin {
        static PIN: OnceLock<Pin> = OnceLock::new();
        PIN.get_or_init(|| {
            let table: toml::Table = PIN_TOML.parse().expect("the restic pin is TOML");
            let field = |name: &str| {
                table
                    .get(name)
                    .and_then(toml::Value::as_str)
                    .unwrap_or_else(|| panic!("the restic pin has no {name}"))
                    .to_string()
            };
            Pin {
                version: field("version"),
                exe_sha256: field("exe_sha256").to_ascii_lowercase(),
            }
        })
        .clone()
    }

    /// The compiled pin's version with `exe_sha256` expected instead (`LIL_TEST_RESTIC_PIN`).
    #[must_use]
    pub fn expecting(exe_sha256: &str) -> Pin {
        Pin {
            exe_sha256: exe_sha256.to_ascii_lowercase(),
            ..Pin::compiled()
        }
    }

    /// Test support only, never called by the core: the compiled pin's version expecting the
    /// file at `exe` as it is now (the stand-in restic). A file that can't be read expects
    /// nothing any file has.
    #[doc(hidden)]
    pub fn for_tests_of_file(exe: &Path) -> Pin {
        let hash = crate::store::fsops::open_read_denying_writes(exe)
            .ok()
            .and_then(|mut file| sha256_of(&mut file));
        Pin::expecting(&hash.unwrap_or_default())
    }
}

/// What [`check`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExeState {
    /// The file's SHA-256 is the pin's.
    Matches,
    /// There is no file there.
    Missing,
    /// A file is there whose SHA-256 isn't the pin's.
    Mismatch,
    /// It, or a folder from the tools root down to it, is a symbolic link or a junction, or
    /// its handle's final path isn't its canonical path.
    Linked,
    /// Something is there that can't be opened or read: another program may hold the file, or
    /// it is a folder.
    Unreadable,
}

/// Why a restic start is refused for a missing exe, and `lil doctor`'s detail (Appendix L).
pub const MISSING: &str =
    "restic.exe is missing; reinstall LILITH, or run lil dev fetch-tools in a development checkout";

/// Why a restic start is refused for an exe that doesn't match, and `lil doctor`'s detail
/// (Appendix L).
pub const MISMATCH: &str = "restic.exe doesn't match its pin, so it won't be run; reinstall LILITH";

/// Why a restic start is refused for an exe reached through a link, and `lil doctor`'s detail
/// (Appendix L).
pub const LINKED: &str = "restic.exe is reached through a link, so it isn't run; reinstall LILITH, \
     or run lil dev fetch-tools in a development checkout";

/// Why a restic start is refused for an exe that can't be opened or read, and `lil doctor`'s
/// detail (Appendix L).
pub const UNREADABLE: &str = "restic.exe can't be read, so it isn't run; another program may be holding it, so try again later";

/// Whether the file at `exe` is the one `pin` names (module docs). Blocking.
pub fn check(exe: &Path, pin: &Pin) -> ExeState {
    match hold(exe, pin) {
        Ok(_) => ExeState::Matches,
        Err(state) => state,
    }
}

/// restic.exe as [`hold`] checked it: the handle that keeps it from being written, renamed or
/// deleted, and the canonical path to start it by.
#[derive(Debug)]
pub struct Held {
    _file: File,
    path: PathBuf,
}

impl Held {
    /// The path to start restic by: the file's canonical path, without its `\\?\` prefix.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The file at `exe`, held so that nobody can write, rename or delete it, when it is the one
/// `pin` names and is reached through no link from the tools root down; else what it is
/// instead, never [`ExeState::Matches`] (module docs). Blocking.
pub fn hold(exe: &Path, pin: &Pin) -> Result<Held, ExeState> {
    if exe.as_os_str().is_empty() {
        return Err(ExeState::Missing);
    }
    let exe = std::path::absolute(exe).map_err(|_| ExeState::Unreadable)?;
    let canonical = match std::fs::canonicalize(lil_platform::fs::long_path(&exe)) {
        Ok(canonical) => canonical,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ExeState::Missing),
        Err(_) => return Err(ExeState::Unreadable),
    };
    for path in std::iter::once(exe.as_path()).chain(tools_folders(&exe)) {
        match lil_platform::fs::reparse_tag(path) {
            Ok(None) => {}
            Ok(Some(tag)) if is_link(tag) => {
                return Err(ExeState::Linked);
            }
            Ok(Some(_)) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(ExeState::Missing);
            }
            Err(_) => return Err(ExeState::Unreadable),
        }
    }
    let mut file = match crate::store::fsops::open_read_denying_writes(&exe) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ExeState::Missing),
        Err(_) => return Err(ExeState::Unreadable),
    };
    match file.metadata() {
        Ok(meta) if meta.is_file() => {}
        _ => return Err(ExeState::Unreadable),
    }
    match lil_platform::fs::final_path(&file) {
        Ok(real) if real == canonical => {}
        Ok(_) => return Err(ExeState::Linked),
        Err(_) => return Err(ExeState::Unreadable),
    }
    let Some(sha256) = sha256_of(&mut file) else {
        return Err(ExeState::Unreadable);
    };
    if sha256 != pin.exe_sha256 {
        return Err(ExeState::Mismatch);
    }
    Ok(Held {
        _file: file,
        path: lil_platform::paths::strip_verbatim(&canonical),
    })
}

/// Whether a reparse point with `tag` is a link: a name surrogate (a symbolic link, a junction
/// or mount point), as everywhere else in the suite. A cloud or deduplicated file isn't.
fn is_link(tag: u32) -> bool {
    lil_platform::fs::is_name_surrogate(tag)
}

/// The folders from the tools root down to the absolute path `exe`, its own folder last: up to
/// the nearest one named `tools`, or with none its own folder only (module docs).
fn tools_folders(exe: &Path) -> Vec<&Path> {
    let mut folders = Vec::new();
    for folder in exe.ancestors().skip(1) {
        if folder.file_name().is_none() {
            break;
        }
        folders.push(folder);
        if folder
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("tools"))
        {
            return folders;
        }
    }
    folders.truncate(1);
    folders
}

/// The SHA-256 of what `file` holds from where it is read now, lowercase hex.
fn sha256_of(file: &mut File) -> Option<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::fsops::{
        append_line_locked, remove_file, touch_workspace_local_file, write_file_atomic,
    };

    #[test] // spec: OPS-049
    fn the_compiled_pin_is_the_checked_in_one() {
        let pin = Pin::compiled();
        assert_eq!(pin.version, "0.20.0");
        assert_eq!(pin.exe_sha256.len(), 64);
        assert!(pin.exe_sha256.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(Pin::expecting("ABC").exe_sha256, "abc");
        assert_eq!(Pin::expecting("abc").version, "0.20.0");
    }

    #[test] // spec: OPS-049
    fn a_file_matches_only_its_own_hash() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("restic.exe");
        assert_eq!(check(&exe, &Pin::compiled()), ExeState::Missing);
        write_file_atomic(&exe, b"one").unwrap();
        let pin = Pin::for_tests_of_file(&exe);
        assert_eq!(check(&exe, &pin), ExeState::Matches);
        assert_eq!(check(&exe, &Pin::compiled()), ExeState::Mismatch);
        // Another file: no longer the pinned one.
        write_file_atomic(&exe, b"other").unwrap();
        assert_eq!(check(&exe, &pin), ExeState::Mismatch);
        assert_eq!(
            check(&exe, &Pin::for_tests_of_file(&exe)),
            ExeState::Matches
        );
        // A folder can't be read as restic.exe.
        assert_eq!(check(dir.path(), &pin), ExeState::Unreadable);
    }

    #[test] // spec: OPS-049
    fn while_the_checked_handle_is_held_the_exe_cant_be_written_swapped_or_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("restic.exe");
        write_file_atomic(&exe, b"pinned").unwrap();
        let pin = Pin::for_tests_of_file(&exe);
        let held = hold(&exe, &pin).expect("the pinned file");
        // Another file renamed over it, a write into it and a delete are all refused.
        assert!(write_file_atomic(&exe, b"swapped").is_err());
        assert!(append_line_locked(&exe, "more").is_err());
        assert!(remove_file(&exe).is_err());
        // Another reader, as Windows is when it starts the exe, is let in.
        assert_eq!(check(&exe, &pin), ExeState::Matches);
        drop(held);
        write_file_atomic(&exe, b"swapped").unwrap();
        assert_eq!(check(&exe, &pin), ExeState::Mismatch);
    }

    /// The hash is read on every start: a file swapped for another of the same size, its
    /// modification time set back, is caught.
    #[test] // spec: OPS-049
    fn a_same_size_swap_with_its_time_set_back_is_caught() {
        let dir = tempfile::tempdir().unwrap();
        // The thumbnail cache's touch is the store's one way to set a file's time.
        let exe = dir.path().join("thumbs").join("restic.exe");
        crate::store::fsops::ensure_dir(exe.parent().unwrap()).unwrap();
        write_file_atomic(&exe, b"pinned").unwrap();
        let pin = Pin::for_tests_of_file(&exe);
        assert_eq!(check(&exe, &pin), ExeState::Matches);
        let modified = std::fs::metadata(&exe).unwrap().modified().unwrap();
        write_file_atomic(&exe, b"swappd").unwrap();
        touch_workspace_local_file(dir.path(), &exe, modified).unwrap();
        let meta = std::fs::metadata(&exe).unwrap();
        assert_eq!((meta.len(), meta.modified().unwrap()), (6, modified));
        assert_eq!(check(&exe, &pin), ExeState::Mismatch);
    }

    /// Only a symbolic link or a junction is a link; a cloud, deduplicated or WCI reparse
    /// point isn't refused.
    #[test] // spec: OPS-049
    fn only_symbolic_links_and_junctions_are_links() {
        /// `IO_REPARSE_TAG_SYMLINK`.
        const SYMLINK: u32 = 0xA000_000C;
        /// `IO_REPARSE_TAG_DEDUP`, `IO_REPARSE_TAG_CLOUD_6`, `IO_REPARSE_TAG_WCI_1`.
        const NOT_LINKS: [u32; 3] = [0x8000_0013, 0x9000_601A, 0x9000_1018];
        assert!(is_link(SYMLINK));
        assert!(is_link(lil_platform::fs::IO_REPARSE_TAG_MOUNT_POINT));
        for tag in NOT_LINKS {
            assert!(!is_link(tag), "{tag:#x}");
        }
    }

    /// The tools root is the nearest folder named `tools` above restic.exe, else its own
    /// folder.
    #[test] // spec: OPS-049
    fn the_folders_checked_run_from_the_tools_root_down() {
        let dev = Path::new(r"C:\src\LILITH\build\tools\restic\restic.exe");
        assert_eq!(
            tools_folders(dev),
            [
                Path::new(r"C:\src\LILITH\build\tools\restic"),
                Path::new(r"C:\src\LILITH\build\tools"),
            ]
        );
        let installed = Path::new(r"C:\Local\LILITHSuite\current\Tools\restic.exe");
        assert_eq!(
            tools_folders(installed),
            [Path::new(r"C:\Local\LILITHSuite\current\Tools")]
        );
        let elsewhere = Path::new(r"C:\target\debug\lil-test-restic.exe");
        assert_eq!(tools_folders(elsewhere), [Path::new(r"C:\target\debug")]);
    }
}
