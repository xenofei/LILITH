//! The pinned backup tool (OPS-049; Appendix L "The pinned tool"): the pin compiled into the
//! core from `tools/pins/restic.toml`, and the check every restic start makes against it.
//!
//! Before each restic start, [`hold`] opens restic.exe for reading with `FILE_SHARE_READ` only,
//! so while its handle is held Windows refuses any write to the file, rename or delete, and
//! compares the file's SHA-256, read through that handle, with the pin's `exe_sha256`. The
//! runner keeps the handle until restic has started ([`crate::backup::restic::Restic`]), so the
//! file that runs is the file that was checked. The hash is read again only when the size or
//! modification time, read through the handle, changes (the hashes are kept per path, for the
//! life of the process). A missing file, one that doesn't match, and one that can't be opened
//! or read (another program may hold it) are never run: the runner ends the call as a failure
//! in [`MISSING`]'s, [`MISMATCH`]'s or [`UNREADABLE`]'s words, and `lil doctor`'s
//! `backup.restic` line uses the same check ([`check`]). Both read the file, so they run on a
//! blocking thread, as every restic call does.
//!
//! On a test channel only, `LIL_TEST_RESTIC_PIN` replaces the expected hash, as
//! `LIL_TEST_RESTIC_EXE` replaces the exe (`CoreConfig::for_env`), so a test core can pin the
//! stand-in restic.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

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

/// Why a restic start is refused for an exe that can't be opened or read, and `lil doctor`'s
/// detail (Appendix L).
pub const UNREADABLE: &str = "restic.exe can't be read, so it isn't run; another program may be holding it, so try again later";

/// A file's hash, kept with the size and modification time it was read at.
struct Hashed {
    len: u64,
    modified: Option<SystemTime>,
    sha256: String,
}

/// Whether the file at `exe` is the one `pin` names (module docs). Blocking.
pub fn check(exe: &Path, pin: &Pin) -> ExeState {
    match hold(exe, pin) {
        Ok(_) => ExeState::Matches,
        Err(state) => state,
    }
}

/// The file at `exe`, opened so that nobody can write, rename or delete it while the handle is
/// held, when it is the one `pin` names; else what it is instead, never
/// [`ExeState::Matches`] (module docs). Blocking.
pub fn hold(exe: &Path, pin: &Pin) -> Result<File, ExeState> {
    static HASHED: OnceLock<Mutex<HashMap<PathBuf, Hashed>>> = OnceLock::new();
    if exe.as_os_str().is_empty() {
        return Err(ExeState::Missing);
    }
    let mut file = match crate::store::fsops::open_read_denying_writes(exe) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(ExeState::Missing),
        Err(_) => return Err(ExeState::Unreadable),
    };
    let meta = match file.metadata() {
        Ok(meta) if meta.is_file() => meta,
        _ => return Err(ExeState::Unreadable),
    };
    let (len, modified) = (meta.len(), meta.modified().ok());
    let hashed = HASHED.get_or_init(Mutex::default);
    let known = hashed
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(exe)
        .filter(|h| h.len == len && h.modified == modified)
        .map(|h| h.sha256.clone());
    let sha256 = match known {
        Some(sha256) => sha256,
        None => {
            let Some(sha256) = sha256_of(&mut file) else {
                return Err(ExeState::Unreadable);
            };
            hashed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(
                    exe.to_path_buf(),
                    Hashed {
                        len,
                        modified,
                        sha256: sha256.clone(),
                    },
                );
            sha256
        }
    };
    if sha256 == pin.exe_sha256 {
        Ok(file)
    } else {
        Err(ExeState::Mismatch)
    }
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
    use crate::store::fsops::{append_line_locked, remove_file, write_file_atomic};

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
    fn a_file_matches_only_its_own_hash_and_is_read_again_when_it_changes() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("restic.exe");
        assert_eq!(check(&exe, &Pin::compiled()), ExeState::Missing);
        write_file_atomic(&exe, b"one").unwrap();
        let pin = Pin::for_tests_of_file(&exe);
        assert_eq!(check(&exe, &pin), ExeState::Matches);
        assert_eq!(check(&exe, &Pin::compiled()), ExeState::Mismatch);
        // Another size: hashed again, and no longer the pinned file.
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
}
