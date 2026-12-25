//! Volume lookup behind a trait so tests can inject a fake (`GetVolumePathNameW` in production),
//! the free space of a volume (`GetDiskFreeSpaceExW`), its GUID
//! (`GetVolumeNameForVolumeMountPointW`), and the mounted volumes with their GUIDs and physical
//! disks, which find a backup drive by identity, never by letter (OPS-051).

use std::ffi::OsString;
use std::fmt::Debug;
use std::fs::OpenOptions;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_MORE_DATA, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_SHARE_READ, FILE_SHARE_WRITE, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose,
    GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW,
    GetVolumePathNameW, GetVolumePathNamesForVolumeNameW, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{DISK_EXTENT, VOLUME_DISK_EXTENTS};
use windows::core::PCWSTR;

/// Finds the root of the volume a path lives on (`C:\`, `\server\share\`, or a mount point).
pub trait VolumeResolver: Send + Sync + Debug {
    fn volume_root(&self, path: &Path) -> io::Result<PathBuf>;
}

/// Production resolver: `GetVolumePathNameW`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemVolumeResolver;

impl VolumeResolver for SystemVolumeResolver {
    fn volume_root(&self, path: &Path) -> io::Result<PathBuf> {
        // The path may not exist yet (a fresh local_dir). Try the path, then each ancestor,
        // so a missing leaf still resolves to the volume that would hold it.
        let mut last_err = None;
        for candidate in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
            match query(candidate) {
                Ok(root) => return Ok(root),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err.unwrap_or_else(|| io::Error::from(io::ErrorKind::InvalidInput)))
    }
}

/// Volume root of `path` using the real Windows resolver.
pub fn volume_root(path: &Path) -> io::Result<PathBuf> {
    SystemVolumeResolver.volume_root(path)
}

/// The bytes free to the caller on the volume that holds `path` (or would hold it: a missing
/// path is resolved through its ancestors, as [`volume_root`] does). The jobs' disk preflight
/// reads it (CORE-128).
pub fn free_bytes(path: &Path) -> io::Result<u64> {
    let root = volume_root(path)?;
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated and outlives the call; `free` is a valid u64 to write.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&raw mut free), None, None) }
        .map_err(|e| io::Error::from_raw_os_error(win32_code(&e)))?;
    Ok(free)
}

/// The GUID of the volume that holds `path` (or would hold it, as [`volume_root`] resolves it),
/// lower case, as `\\?\Volume{<GUID>}\` names it: the volume's own id, the same whatever
/// letter or folder it is mounted at. Read only. A network share has none (an error).
pub fn volume_guid(path: &Path) -> io::Result<String> {
    let root = volume_root(path)?;
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    // A volume name is `\\?\Volume{GUID}\`: 49 UTF-16 units and its NUL; MAX_PATH is ample.
    let mut buf = vec![0u16; 261];
    // SAFETY: `wide` is NUL-terminated and outlives the call; `buf` is a valid writable slice.
    unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(wide.as_ptr()), &mut buf) }
        .map_err(|e| io::Error::from_raw_os_error(win32_code(&e)))?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let name = String::from_utf16_lossy(&buf[..len]);
    bare_guid_of(&name).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the volume's name {name:?} holds no GUID"),
        )
    })
}

/// The GUID in a volume name `\\?\Volume{<GUID>}\`, lower case and without its braces ([`guid_of`]
/// gives it as Windows writes it, which identifies a backup drive).
fn bare_guid_of(name: &str) -> Option<String> {
    let guid = name.split_once('{')?.1.split_once('}')?.0;
    let shaped = guid.len() == 36
        && guid.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    shaped.then(|| guid.to_ascii_lowercase())
}

/// A mounted volume, as the backup drive list sees it (OPS-051; Appendix L "Drives that could
/// be a destination").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// The volume GUID as Windows names the volume (`\\?\Volume{…}\`), braces included:
    /// `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`. It is what identifies a drive; the root isn't.
    pub guid: String,
    /// Where it is mounted now: a drive letter's root (`X:\`), else its first mount folder.
    /// Used for the moment only, never stored.
    pub root: PathBuf,
    /// Its volume label, `""` when it has none.
    pub label: String,
    /// The physical disks it lies on (one disk number per extent, deduplicated): one for a
    /// partition, several for a volume that spans disks, none when Windows can't say.
    /// Known limit: a volume on a Storage Spaces virtual disk or a mounted VHD reports the
    /// virtual disk's number, not the physical disks beneath it, so a volume on a physical disk
    /// that also backs such a virtual disk isn't seen as sharing it.
    pub disks: Vec<u32>,
    /// A fixed or removable drive (`DRIVE_FIXED` or `DRIVE_REMOVABLE`): not a network, optical
    /// or RAM drive.
    pub fixed: bool,
    /// The bytes free to this user on it (`0` when that can't be read).
    pub free_bytes: u64,
}

/// `GetDriveTypeW`'s `DRIVE_REMOVABLE` and `DRIVE_FIXED` (winbase.h).
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// The mounted volumes (`FindFirstVolumeW` / `FindNextVolumeW`), each with a mount path. A
/// volume mounted nowhere (no letter, no mount folder) can't hold a destination and is left
/// out, and so is a drive with no media in it (see `label_or_no_media`). Read-only: nothing on
/// a volume is opened but the volume device itself, with no access rights, for its disk
/// extents.
pub fn volumes() -> Vec<Volume> {
    let mut name = vec![0u16; 64];
    // SAFETY: `name` is a writable slice; the handle is closed below.
    let Ok(find) = (unsafe { FindFirstVolumeW(&mut name) }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    loop {
        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let volume_name = String::from_utf16_lossy(&name[..len]);
        if let Some(v) = describe(&volume_name) {
            out.push(v);
        }
        // SAFETY: `find` is open; `name` is a writable slice.
        if unsafe { FindNextVolumeW(find, &mut name) }.is_err() {
            break;
        }
    }
    // SAFETY: `find` came from FindFirstVolumeW and is closed once.
    let _ = unsafe { FindVolumeClose(find) };
    out
}

/// The physical disks of the volume that holds `path` (or would hold it: a missing path is
/// resolved through its nearest existing folder, with links and `subst` drives followed).
/// Empty when Windows can't say (a network share among the cases).
pub fn disks_of(path: &Path) -> Vec<u32> {
    let existing = path
        .ancestors()
        .filter(|p| !p.as_os_str().is_empty())
        .find_map(|p| std::fs::canonicalize(p).ok());
    let Some(existing) = existing else {
        return Vec::new();
    };
    let Ok(root) = volume_root(&existing) else {
        return Vec::new();
    };
    let mut root_text = crate::paths::strip_verbatim(&root)
        .to_string_lossy()
        .into_owned();
    if !root_text.ends_with('\\') {
        root_text.push('\\');
    }
    let wide: Vec<u16> = root_text.encode_utf16().chain(Some(0)).collect();
    let mut name = vec![0u16; 64];
    // SAFETY: `wide` is NUL-terminated and outlives the call; `name` is a writable slice.
    if unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(wide.as_ptr()), &mut name) }.is_err() {
        return Vec::new();
    }
    let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    disks(&String::from_utf16_lossy(&name[..len]))
}

/// The `{…}` GUID of a volume name `\\?\Volume{…}\`; `None` for anything else.
fn guid_of(volume_name: &str) -> Option<String> {
    let rest = volume_name.strip_prefix(r"\\?\Volume")?;
    let guid = rest.strip_suffix('\\').unwrap_or(rest);
    (guid.len() == 38 && guid.starts_with('{') && guid.ends_with('}')).then(|| guid.to_string())
}

/// The [`Volume`] for the volume name `\\?\Volume{…}\`, or `None` when it has no GUID or is
/// mounted nowhere.
fn describe(volume_name: &str) -> Option<Volume> {
    let guid = guid_of(volume_name)?;
    let root = mount_path(volume_name)?;
    let wide: Vec<u16> = volume_name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
    let mut label = vec![0u16; 261];
    // SAFETY: `wide` is NUL-terminated; `label` is a writable slice; nothing else is requested.
    let got = unsafe {
        GetVolumeInformationW(
            PCWSTR(wide.as_ptr()),
            Some(&mut label),
            None,
            None,
            None,
            None,
        )
    };
    let label = label_or_no_media(got.map(|()| {
        let len = label.iter().position(|&c| c == 0).unwrap_or(label.len());
        String::from_utf16_lossy(&label[..len])
    }))?;
    let mut free = 0u64;
    // SAFETY: `wide` is NUL-terminated; `free` is a valid u64 to write.
    let free_bytes = match unsafe {
        GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&raw mut free), None, None)
    } {
        Ok(()) => free,
        Err(_) => 0,
    };
    Some(Volume {
        guid,
        root,
        label,
        disks: disks(volume_name),
        fixed: kind == DRIVE_FIXED || kind == DRIVE_REMOVABLE,
        free_bytes,
    })
}

/// `ERROR_NOT_READY` and `ERROR_NO_MEDIA_IN_DRIVE` (winerror.h): a drive with no media in it.
const ERROR_NOT_READY: u32 = 21;
const ERROR_NO_MEDIA_IN_DRIVE: u32 = 1112;

/// The volume's label from `GetVolumeInformationW`'s result, or `None` when the drive has no
/// media in it (an empty card-reader slot or disc drive): such a volume is left out of
/// [`volumes`], since it can hold nothing, and its unreadable disk would otherwise list it with
/// a false reason. Any other failure keeps the volume, with no label.
fn label_or_no_media(got: windows::core::Result<String>) -> Option<String> {
    match got {
        Ok(label) => Some(label),
        Err(e) => {
            let no_media = [ERROR_NOT_READY, ERROR_NO_MEDIA_IN_DRIVE]
                .iter()
                .any(|&code| e.code() == windows::core::HRESULT::from_win32(code));
            (!no_media).then(String::new)
        }
    }
}

/// Where the volume is mounted (`GetVolumePathNamesForVolumeNameW`): its drive letter's root
/// when it has one, else its first mount folder.
fn mount_path(volume_name: &str) -> Option<PathBuf> {
    let wide: Vec<u16> = volume_name.encode_utf16().chain(Some(0)).collect();
    let mut buf = vec![0u16; 1024];
    let mut needed = 0u32;
    // SAFETY: `wide` is NUL-terminated; `buf` is a writable slice; `needed` a valid u32.
    let mut got = unsafe {
        GetVolumePathNamesForVolumeNameW(PCWSTR(wide.as_ptr()), Some(&mut buf), &raw mut needed)
    };
    if got.is_err() && needed as usize > buf.len() {
        buf = vec![0u16; needed as usize];
        // SAFETY: as above, with a buffer of the size Windows asked for.
        got = unsafe {
            GetVolumePathNamesForVolumeNameW(PCWSTR(wide.as_ptr()), Some(&mut buf), &raw mut needed)
        };
    }
    got.ok()?;
    // A list of NUL-terminated strings, ended by an empty one.
    let paths: Vec<String> = buf
        .split(|&c| c == 0)
        .take_while(|p| !p.is_empty())
        .map(String::from_utf16_lossy)
        .collect();
    let letter = paths.iter().find(|p| p.len() == 3 && p.ends_with(":\\"));
    letter.or(paths.first()).map(PathBuf::from)
}

/// The disk numbers of the volume `\\?\Volume{…}\` (`IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS` on
/// the volume device, opened with no access rights, which needs no elevation): one per extent,
/// sorted and deduplicated. Empty when the volume has no disk extents (an optical or RAM drive)
/// or the call fails.
fn disks(volume_name: &str) -> Vec<u32> {
    // The device is the volume name without its trailing backslash.
    let device = volume_name.strip_suffix('\\').unwrap_or(volume_name);
    let Ok(file) = OpenOptions::new()
        .access_mode(0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
        .open(device)
    else {
        return Vec::new();
    };
    let handle = HANDLE(file.as_raw_handle());
    // Room for 32 extents first; a volume on more disks says how many it has.
    let mut extents = 32usize;
    loop {
        let bytes = size_of::<VOLUME_DISK_EXTENTS>() + extents * size_of::<DISK_EXTENT>();
        // u64 words keep the buffer aligned for DISK_EXTENT's i64 fields.
        let mut buf = vec![0u64; bytes.div_ceil(8)];
        let mut returned = 0u32;
        // SAFETY: the handle is open while `file` lives; `buf` is writable for the size passed.
        let got = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
                None,
                0,
                Some(buf.as_mut_ptr().cast()),
                (buf.len() * 8) as u32,
                Some(&raw mut returned),
                None,
            )
        };
        let head = buf.as_ptr().cast::<VOLUME_DISK_EXTENTS>();
        // SAFETY: the buffer is at least one VOLUME_DISK_EXTENTS long and aligned for it.
        let count = unsafe { (*head).NumberOfDiskExtents } as usize;
        match got {
            Ok(()) => {
                // Only the extents Windows wrote (`returned` bytes) are read.
                let written = (returned as usize)
                    .saturating_sub(std::mem::offset_of!(VOLUME_DISK_EXTENTS, Extents))
                    / size_of::<DISK_EXTENT>();
                let count = count.min(written).min(extents + 1);
                // SAFETY: Windows wrote `count` extents from `Extents` on, inside the buffer.
                let first = unsafe { std::ptr::addr_of!((*head).Extents).cast::<DISK_EXTENT>() };
                let mut numbers: Vec<u32> = (0..count)
                    // SAFETY: `i < count`, each extent inside the buffer, as above.
                    .map(|i| unsafe { (*first.add(i)).DiskNumber })
                    .collect();
                numbers.sort_unstable();
                numbers.dedup();
                return numbers;
            }
            Err(e) if e.code() == ERROR_MORE_DATA.to_hresult() && count > extents => {
                extents = count;
            }
            Err(_) => return Vec::new(),
        }
    }
}

/// The bytes free on every fake volume: room for any test's backups.
const FAKE_FREE_BYTES: u64 = 1 << 40;

/// Where fake volumes are in use, the physical disk of the folders a backup protects (the
/// workspace and the settings folder): a fake volume on this disk shares their disk.
pub const FAKE_PROTECTED_DISK: u32 = 0;

/// Test channels only: the fake volumes of the file `LIL_TEST_FAKE_VOLUMES` names, read again on
/// every call, so a test plugs a drive in or out by rewriting it (QA-066, OPS-090). The file is a
/// JSON array of `{"guid", "label", "root", "kind", "disk"}`: the volume GUID with its braces,
/// its label, its root (a folder under the test's own folder), `"removable"` or `"fixed"` (any
/// other kind is a drive that can't hold backups, such as a network drive) and its physical disk
/// number ([`FAKE_PROTECTED_DISK`] is the disk of the folders a backup protects). Each has
/// [`FAKE_FREE_BYTES`] free. A missing or unreadable file, or one that isn't
/// such an array, is no volume at all; an entry without a `guid` or a `root` is left out.
pub fn fake_volumes(file: &Path) -> Vec<Volume> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Array(rows)) = serde_json::from_str(&text) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|row| {
            Some(Volume {
                guid: row["guid"].as_str()?.to_string(),
                root: PathBuf::from(row["root"].as_str()?),
                label: row["label"].as_str().unwrap_or_default().to_string(),
                disks: row["disk"]
                    .as_u64()
                    .and_then(|d| u32::try_from(d).ok())
                    .into_iter()
                    .collect(),
                fixed: matches!(row["kind"].as_str(), Some("removable" | "fixed")),
                free_bytes: FAKE_FREE_BYTES,
            })
        })
        .collect()
}

fn query(path: &Path) -> io::Result<PathBuf> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // 32768 UTF-16 units is the maximum extended-length path size.
    let mut buf = vec![0u16; 32768];
    // SAFETY: `wide` is NUL-terminated and outlives the call; `buf` is a valid writable slice.
    unsafe { GetVolumePathNameW(PCWSTR(wide.as_ptr()), &mut buf) }
        .map_err(|e| io::Error::from_raw_os_error(win32_code(&e)))?;
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(PathBuf::from(OsString::from_wide(&buf[..len])))
}

/// Win32 error code out of an HRESULT built by `HRESULT_FROM_WIN32`.
fn win32_code(e: &windows::core::Error) -> i32 {
    let hr = e.code().0 as u32;
    if hr & 0xFFFF_0000 == 0x8007_0000 {
        (hr & 0xFFFF) as i32
    } else {
        hr as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fake volumes' file: each entry with its fields, an unusable kind and a missing disk
    /// kept, an entry without a root left out, and no file or a file that isn't a list read as
    /// no volume.
    #[test] // spec: QA-066, OPS-090
    fn fake_volumes_come_from_the_file_each_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("volumes.json");
        assert_eq!(fake_volumes(&file), Vec::new(), "no file");
        let rows = serde_json::json!([
            {"guid": "{aaaaaaaa-0000-0000-0000-000000000001}", "label": "BLUE",
             "root": dir.path().join("blue"), "kind": "removable", "disk": 7},
            {"guid": "{aaaaaaaa-0000-0000-0000-000000000002}", "label": "NET",
             "root": dir.path().join("net"), "kind": "network"},
            {"guid": "{aaaaaaaa-0000-0000-0000-000000000003}", "label": "no root"}
        ]);
        std::fs::write(&file, rows.to_string()).unwrap();
        assert_eq!(
            fake_volumes(&file),
            [
                Volume {
                    guid: "{aaaaaaaa-0000-0000-0000-000000000001}".into(),
                    root: dir.path().join("blue"),
                    label: "BLUE".into(),
                    disks: vec![7],
                    fixed: true,
                    free_bytes: FAKE_FREE_BYTES,
                },
                Volume {
                    guid: "{aaaaaaaa-0000-0000-0000-000000000002}".into(),
                    root: dir.path().join("net"),
                    label: "NET".into(),
                    disks: Vec::new(),
                    fixed: false,
                    free_bytes: FAKE_FREE_BYTES,
                },
            ]
        );
        // Read again on each call: an empty list unplugs every drive.
        std::fs::write(&file, "[]").unwrap();
        assert_eq!(fake_volumes(&file), Vec::new());
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(fake_volumes(&file), Vec::new(), "not a list");
    }

    /// Read-only: asks Windows for the volume of the temp directory (does not write anything).
    #[test] // spec: ARCH-097
    fn system_resolver_returns_drive_root_for_existing_and_missing_paths() {
        let tmp = std::env::temp_dir();
        let root = volume_root(&tmp).unwrap();
        assert!(root.to_string_lossy().ends_with('\\'), "{root:?}");
        let missing = tmp.join("lil-platform-no-such-dir").join("child");
        assert_eq!(volume_root(&missing).unwrap(), root);
    }

    /// Read-only: the temp directory's volume has some free space, and a missing child of it
    /// reports the same volume's figure.
    #[test] // spec: CORE-128
    fn free_bytes_reads_the_volume_of_a_missing_path() {
        let tmp = std::env::temp_dir();
        assert!(free_bytes(&tmp).unwrap() > 0);
        assert!(free_bytes(&tmp.join("lil-platform-no-such-dir").join("child")).unwrap() > 0);
    }

    /// Read-only: the temp directory's volume has a GUID, the same for a missing child of it.
    #[test] // spec: QA-109
    fn volume_guid_reads_the_volume_of_a_missing_path() {
        let tmp = std::env::temp_dir();
        let guid = volume_guid(&tmp).unwrap();
        assert_eq!(
            bare_guid_of(&format!("\\\\?\\Volume{{{guid}}}\\")),
            Some(guid.clone())
        );
        assert_eq!(
            volume_guid(&tmp.join("lil-platform-no-such-dir").join("child")).unwrap(),
            guid
        );
        assert_eq!(
            bare_guid_of(r"\\?\Volume{1B2C3D4E-0000-1111-2222-333344445555}\").as_deref(),
            Some("1b2c3d4e-0000-1111-2222-333344445555")
        );
        assert_eq!(bare_guid_of(r"\\?\Volume{not-a-guid}\"), None);
    }

    /// Read-only: the temp folder's volume is listed by its GUID, with its current root, as a
    /// fixed or removable drive on at least one disk, and `disks_of` a path on it, even one that
    /// doesn't exist yet, names the same disks.
    #[test] // spec: OPS-051
    fn volumes_list_the_temp_volume_by_guid_with_its_disks() {
        let tmp = std::env::temp_dir();
        let root = volume_root(&tmp).unwrap();
        let all = volumes();
        let here = all
            .iter()
            .find(|v| same_root(&v.root, &root))
            .unwrap_or_else(|| panic!("{root:?} not in {all:?}"));
        assert!(
            here.guid.starts_with('{') && here.guid.ends_with('}') && here.guid.len() == 38,
            "{here:?}"
        );
        assert!(here.fixed, "{here:?}");
        assert!(!here.disks.is_empty(), "{here:?}");
        assert!(here.free_bytes > 0, "{here:?}");
        assert_eq!(disks_of(&tmp), here.disks);
        assert_eq!(
            disks_of(&tmp.join("lil-platform-no-such-dir").join("child")),
            here.disks
        );
        let guids: std::collections::BTreeSet<&str> = all.iter().map(|v| v.guid.as_str()).collect();
        assert_eq!(guids.len(), all.len(), "one entry per volume: {all:?}");
    }

    fn same_root(a: &Path, b: &Path) -> bool {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }

    /// The GUID out of a volume name, as Windows writes it.
    #[test] // spec: OPS-051
    fn guid_of_a_volume_name() {
        assert_eq!(
            guid_of(r"\\?\Volume{0a1b2c3d-0000-1111-2222-333344445555}\"),
            Some("{0a1b2c3d-0000-1111-2222-333344445555}".to_string())
        );
        assert_eq!(guid_of(r"C:\"), None);
        assert_eq!(guid_of(r"\\?\Volume{short}\"), None);
    }

    /// A drive with no media in it (an empty card-reader slot) is left out; any other failure
    /// to read the label keeps the volume, unlabelled.
    #[test] // spec: OPS-051
    fn a_drive_with_no_media_is_left_out() {
        use windows::core::{Error, HRESULT};
        let err = |code: u32| Err(Error::from_hresult(HRESULT::from_win32(code)));
        assert_eq!(
            label_or_no_media(Ok("Backups".into())),
            Some("Backups".into())
        );
        assert_eq!(label_or_no_media(err(ERROR_NOT_READY)), None);
        assert_eq!(label_or_no_media(err(ERROR_NO_MEDIA_IN_DRIVE)), None);
        // ERROR_ACCESS_DENIED: the volume is there, its label unknown.
        assert_eq!(label_or_no_media(err(5)), Some(String::new()));
    }
}
