//! Path spellings for comparison and display (ARCH-027, ARCH-097, QA-038).
//!
//! - [`folder_key`] is the one spelling folders are compared by (trusted executable folders,
//!   workspace paths). It is for comparison only and never hashed: the workspace hash keeps its
//!   own plan-1 ASCII-lowercase normalisation (`env::normalise_for_hash`).
//! - [`strip_verbatim`] removes the `\\?\` prefix from a path that is shown, keeping its case.
//! - [`upcase_name`] folds a name the way Windows compares file names without case.
//! - [`may_hand_on`] judges a path given as text, before anything looks it up.

use std::path::{Component, Path, PathBuf};

use windows::Wdk::System::SystemServices::RtlUpcaseUnicodeChar;

use crate::fs::DriveKind;

/// Whether the path `path`, given as text (a caller's, an agent's), may be handed on to whatever
/// reads the disk: the one rule the app and the core both judge such a path by (APP-020,
/// APP-021; CORE-146 for `ref.resolve`). It looks at the text alone, before anything is joined,
/// rebuilt or looked up, and asks only two things: the kind of a drive path's drive
/// (`drive_kind`, at most once, never for any other path) and the folders a network path may lie
/// in (`folders`, read only for a network path). In order:
/// - a `:` anywhere but a drive path's own (`X:` at its start): no, before anything is asked. A
///   path rebuilt part by part lets a later `X:` part replace what came before it, so
///   `x\Z:\a.png` would reach drive Z; this also refuses an alternate data stream (`a.png:s`),
///   a drive-relative path (`Z:a.png`) and `Z:`;
/// - a part that is a reserved device name ([`is_device_name`]: `CON`, `NUL`, `LPT1`,
///   `com1.txt`, `aux .png`, `CONIN$`, …): no, before anything is asked, in a relative path or a
///   drive path alike. Windows opens the device for such a name, and a port may be redirected
///   to a network printer;
/// - a drive path (`X:\…`, `X:/…`, an ASCII letter): yes on a fixed, removable, CD-ROM or RAM
///   disk drive; no on a remote drive, or one whose kind can't be told or that has no volume;
/// - `\\?\…` and `\\.\…` (either slash): no. Any other network path (`\\host\share\…`, either
///   slash): yes only inside one of `folders`, by [`is_inside`]'s text comparison;
/// - anything else: yes only when its first component is a plain name, `.` or `..` (a relative
///   path); so no for a rooted path with no drive (`\a\b`) and for `\??\…`.
///
/// It doesn't follow links: a local junction, or a `subst` drive, that leads to a share is judged
/// by the drive's kind only. Ref forms (`lil://`, `doc:` and the like) are not paths, and not
/// this rule's.
pub fn may_hand_on(
    path: &str,
    drive_kind: impl FnOnce(char) -> DriveKind,
    folders: impl FnOnce() -> Vec<PathBuf>,
) -> bool {
    let drive_colon = is_drive_absolute(path).then_some(1);
    if path
        .char_indices()
        .any(|(i, c)| c == ':' && Some(i) != drive_colon)
    {
        return false;
    }
    if path.split(['\\', '/']).any(is_device_name) {
        return false;
    }
    if is_drive_absolute(path) {
        return matches!(
            drive_kind(char::from(path.as_bytes()[0])),
            DriveKind::Fixed | DriveKind::Removable | DriveKind::CdRom | DriveKind::RamDisk
        );
    }
    if is_unc_like(path) {
        let p = path.replace('/', "\\");
        if p.starts_with(r"\\?\") || p.starts_with(r"\\.\") {
            return false;
        }
        return folders()
            .iter()
            .any(|folder| is_inside(path, &folder.to_string_lossy()));
    }
    matches!(
        Path::new(path).components().next(),
        Some(Component::Normal(_) | Component::CurDir | Component::ParentDir)
    )
}

/// Whether the path part `part` names a reserved DOS device: its text up to the first `.`, with
/// trailing spaces and dots dropped, compared without case, is `CON`, `PRN`, `AUX`, `NUL`,
/// `COM0` to `COM9`, `LPT0` to `LPT9`, `COM¹` to `COM³` or `LPT¹` to `LPT³`. So `NUL.`,
/// `nul.tar.gz` and `aux .png` are devices; `console.png`, `COM10` and `nullable` are not. The
/// console's `CONIN$` and `CONOUT$` are devices as a whole part only (trailing spaces and dots
/// dropped): `conout$.txt` is an ordinary name.
pub fn is_device_name(part: &str) -> bool {
    let whole = part.trim_end_matches([' ', '.']);
    if whole.eq_ignore_ascii_case("CONIN$") || whole.eq_ignore_ascii_case("CONOUT$") {
        return true;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches([' ', '.'])
        .to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    stem.strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "0" | "1"
                    | "2"
                    | "3"
                    | "4"
                    | "5"
                    | "6"
                    | "7"
                    | "8"
                    | "9"
                    | "\u{b9}"
                    | "\u{b2}"
                    | "\u{b3}"
            )
        })
}

/// `C:\…` or `C:/…`: an ASCII letter, its colon and a separator.
/// A spelling test only, not a safety check: [`may_hand_on`] is what judges a path.
pub fn is_drive_absolute(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

/// `\\server\share…`, `//server…`, `\\.\…` or `\\?\…`: not a plain local path.
/// A spelling test only, not a safety check: [`may_hand_on`] is what judges a path.
pub fn is_unc_like(s: &str) -> bool {
    s.starts_with("\\\\") || s.starts_with("//") || s.starts_with("\\/") || s.starts_with("/\\")
}

/// Whether the path `target` is the folder `folder` or inside it, judged on their text alone:
/// `/` read as `\`, ASCII case ignored, a trailing separator ignored, at a component boundary. A
/// target with a `.` or `..` component, or a `\\?\` or `\\.\` prefix, is never inside. Only a
/// folder that names a server and a share (`\\server\share` or deeper) admits anything: a server
/// alone admits none of its shares, and a folder of `\` or `/` admits nothing.
fn is_inside(target: &str, folder: &str) -> bool {
    let norm = |s: &str| {
        s.replace('/', "\\")
            .to_ascii_lowercase()
            .trim_end_matches('\\')
            .to_string()
    };
    let (t, f) = (norm(target), norm(folder));
    let names_a_share = f.strip_prefix(r"\\").is_some_and(|rest| {
        let mut names = rest.split('\\');
        names.next().is_some_and(|server| !server.is_empty())
            && names.next().is_some_and(|share| !share.is_empty())
    });
    if !names_a_share
        || t.starts_with(r"\\?\")
        || t.starts_with(r"\\.\")
        || t.split('\\').any(|c| c == "." || c == "..")
    {
        return false;
    }
    t == f
        || t.strip_prefix(&f)
            .is_some_and(|rest| rest.starts_with('\\'))
}

/// `name` with every UTF-16 unit replaced by `RtlUpcaseUnicodeChar` of it: the operating
/// system's uppercase table, one unit to one unit, independent of locale.
///
/// This is how Windows compares file names without case. Microsoft Learn ("Handling Sorting
/// in Your Applications") names NTFS file names as non-linguistic strings to compare with
/// `CompareStringOrdinal`, whose case-insensitive mode "maps case using the operating system
/// uppercasing table … independent of locale"; NTFS writes that table to each volume's
/// `$UpCase` when it is formatted. `LCMapStringEx(LCMAP_UPPERCASE)` is linguistic instead: it
/// maps both `σ` and `ς` to `Σ` (same page), which NTFS keeps as two names. A volume formatted
/// by an older Windows can carry an older `$UpCase`; characters added to Unicode since then
/// may fold differently there.
pub fn upcase_name(name: &str) -> String {
    let units: Vec<u16> = name
        .encode_utf16()
        // SAFETY: a plain table lookup on a value; it has no pointers and no failure mode.
        .map(|unit| unsafe { RtlUpcaseUnicodeChar(unit) })
        .collect();
    String::from_utf16_lossy(&units)
}

/// A folder's spelling for comparison:
/// - canonical as far as it exists (short names, junctions and `subst` drives resolved): the
///   deepest part of it that exists is canonicalised and a tail that doesn't exist yet keeps
///   the spelling given, so a folder about to be created compares like its existing parent
///   (`C:\Users\Fake\LONGFO~1\new` and `C:\Users\Fake\Long folder\new` are one key);
/// - without `\\?\`, and `\\?\UNC\server\share` as `\\server\share`;
/// - `\` separators;
/// - no trailing separator, except on a bare drive root, which stays `x:\`;
/// - Unicode lowercase.
pub fn folder_key(path: &Path) -> String {
    spelling_key(&canonical_head(path))
}

/// `path` with its deepest existing part canonical and the rest appended as given; `path`
/// itself when no part of it exists, or when a missing part is `..` (which can't be kept as
/// a tail).
fn canonical_head(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut at = path;
    loop {
        if let Ok(mut found) = std::fs::canonicalize(at) {
            found.extend(tail.iter().rev());
            return found;
        }
        match (at.file_name(), at.parent()) {
            (Some(name), Some(parent)) => {
                tail.push(name.to_os_string());
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// The pure half of [`folder_key`]: everything except canonicalisation.
fn spelling_key(path: &Path) -> String {
    let text = strip_verbatim(path).to_string_lossy().replace('/', r"\");
    let trimmed = text.trim_end_matches('\\');
    let key = if trimmed.ends_with(':') {
        format!(r"{trimmed}\")
    } else {
        trimmed.to_string()
    };
    key.to_lowercase()
}

/// `path` relative to the folder `root`, with `/` separators, when it is inside it; `None` when
/// it isn't (or is `root` itself). Inside means under `root` as [`folder_key`] compares folders:
/// canonical (short names, junctions and `subst` drives resolved) and without regard to case.
/// The part of `path` that exists keeps its spelling on disk; a tail that doesn't exist (a file
/// just removed) keeps the spelling given.
pub fn relative_inside(root: &Path, path: &Path) -> Option<String> {
    let root =
        std::fs::canonicalize(root).map_or_else(|_| root.to_path_buf(), |c| strip_verbatim(&c));
    let mut tail: Vec<String> = Vec::new();
    let mut at = path.to_path_buf();
    let found = loop {
        match std::fs::canonicalize(&at) {
            Ok(c) => break strip_verbatim(&c),
            Err(_) => {
                tail.push(at.file_name()?.to_string_lossy().into_owned());
                at = at.parent()?.to_path_buf();
            }
        }
    };
    let mut parts = parts_under(&root, &found)?;
    parts.extend(tail.into_iter().rev());
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// [`relative_inside`] for a `root` and a `path` that are both canonical already (a handle's
/// final path, and a folder canonicalised once and kept): compared the same way, with nothing
/// on disk looked at again, so a link made at `root` since it was canonicalised moves nothing.
pub fn relative_under(root: &Path, path: &Path) -> Option<String> {
    let parts = parts_under(&strip_verbatim(root), &strip_verbatim(path))?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The components of `found` below `root`, when `root` is its prefix as [`folder_key`] compares
/// spellings; both are taken as they are.
fn parts_under(root: &Path, found: &Path) -> Option<Vec<String>> {
    let head: Vec<std::path::Component<'_>> = root.components().collect();
    let all: Vec<std::path::Component<'_>> = found.components().collect();
    if all.len() < head.len() {
        return None;
    }
    let prefix: PathBuf = all[..head.len()].iter().collect();
    if spelling_key(&prefix) != spelling_key(root) {
        return None;
    }
    Some(
        all[head.len()..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect(),
    )
}

/// Removes a leading `\\?\` (and turns `\\?\UNC\server\share` into `\\server\share`). Keeps the
/// case and everything else: for paths that are shown, such as `WorkspaceRef.path`.
pub fn strip_verbatim(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::time::Duration;

    use super::*;
    use crate::process::run_hidden;

    #[test] // spec: ARCH-016, ARCH-073
    fn relative_inside_maps_paths_under_a_folder() {
        let dir = tempfile::Builder::new()
            .prefix("lil-paths-Ünïcödé space-")
            .tempdir()
            .unwrap();
        let root = dir.path().join("Work Space");
        std::fs::create_dir_all(root.join("Notes")).unwrap();
        std::fs::write(root.join("Notes").join("A.txt"), b"a").unwrap();
        // Another case finds the file and keeps the spelling on disk.
        let upper = PathBuf::from(root.to_string_lossy().to_uppercase()).join(r"notes\a.txt");
        assert_eq!(
            relative_inside(&root, &upper).as_deref(),
            Some("Notes/A.txt")
        );
        // A removed file keeps the name given.
        assert_eq!(
            relative_inside(&root, &root.join("Notes").join("gone.png")).as_deref(),
            Some("Notes/gone.png")
        );
        // Outside, beside (a common text prefix is no folder) and the folder itself.
        std::fs::create_dir_all(dir.path().join("Work Space 2")).unwrap();
        assert_eq!(
            relative_inside(&root, &dir.path().join("Work Space 2").join("x")),
            None
        );
        assert_eq!(relative_inside(&root, dir.path()), None);
        assert_eq!(relative_inside(&root, &root), None);
    }

    #[test] // spec: CORE-040
    fn upcase_name_follows_the_system_table() {
        assert_eq!(upcase_name("notes/a.txt"), "NOTES/A.TXT");
        assert_eq!(upcase_name("Ärger"), upcase_name("äRGER"));
        // One name on NTFS: U+1FB3 and U+1FBC.
        assert_eq!(upcase_name("\u{1FB3}"), upcase_name("\u{1FBC}"));
        // Two names on NTFS: final and medial sigma.
        assert_ne!(upcase_name("\u{03C2}"), upcase_name("\u{03C3}"));
        // One unit to one unit: lengths never change.
        for s in ["straße", "İı", "😀x"] {
            assert_eq!(
                upcase_name(s).encode_utf16().count(),
                s.encode_utf16().count(),
                "{s}"
            );
        }
    }

    /// `upcase_name` is the operating system's table; the volume compares names with its own
    /// `$UpCase`, written when it was formatted. Reading `$UpCase` itself needs admin rights, so
    /// the volume is asked the way every program asks it: by file name. A file is made for each
    /// BMP letter that has a one-unit uppercase, and found again under that uppercase; the final
    /// and the medial sigma stay two names. A volume formatted by an older Windows may differ
    /// for letters added to Unicode since (see `upcase_name`). Runs on the temp volume only and
    /// is skipped on a file system that doesn't fold case itself.
    #[test] // spec: CORE-040
    fn upcase_agrees_with_the_volume_for_bmp_letters() {
        let dir = tempfile::tempdir().unwrap();
        let fs_name = crate::fs::volume_info(dir.path()).unwrap().fs_name;
        if !["NTFS", "ReFS"]
            .iter()
            .any(|n| fs_name.eq_ignore_ascii_case(n))
        {
            eprintln!("skipped: the temp volume is {fs_name}; nothing is asserted");
            return;
        }
        let mut checked = 0;
        let mut disagree = Vec::new();
        for unit in 0u32..=0xFFFF {
            let Some(ch) = char::from_u32(unit) else {
                continue; // a surrogate
            };
            if !ch.is_alphabetic() {
                continue;
            }
            let name = ch.to_string();
            let up = upcase_name(&name);
            if up == name || up.encode_utf16().count() != 1 {
                continue;
            }
            // Every letter here is a valid file name character, so a failed write is a failure.
            std::fs::write(dir.path().join(&name), b"x")
                .unwrap_or_else(|e| panic!("U+{unit:04X} can't be a file name: {e}"));
            checked += 1;
            if !dir.path().join(&up).exists() {
                disagree.push(format!("U+{unit:04X}"));
            }
        }
        assert!(checked > 900, "only {checked} letters were checked");
        assert!(
            disagree.is_empty(),
            "the volume does not fold these like upcase_name: {disagree:?}"
        );
        // The other way: letters `upcase_name` leaves alone stay distinct from their neighbours
        // on the volume (a sample of every 7th, in a fresh folder so nothing else is there).
        let other = tempfile::tempdir().unwrap();
        let mut merged = Vec::new();
        for unit in (0u32..0xFFFF).step_by(7) {
            let (Some(ch), Some(next)) = (char::from_u32(unit), char::from_u32(unit + 1)) else {
                continue;
            };
            let (name, next) = (ch.to_string(), next.to_string());
            if !ch.is_alphabetic()
                || upcase_name(&name) != name
                || upcase_name(&next) == upcase_name(&name)
            {
                continue;
            }
            std::fs::write(other.path().join(&name), b"x")
                .unwrap_or_else(|e| panic!("U+{unit:04X} can't be a file name: {e}"));
            if other.path().join(&next).exists() {
                merged.push(format!("U+{unit:04X}"));
            }
        }
        assert!(
            merged.is_empty(),
            "the volume folds these together: {merged:?}"
        );
        // Two names on the volume, as in `upcase_name_follows_the_system_table`.
        std::fs::write(dir.path().join("\u{03C3}x"), b"x").unwrap();
        assert!(dir.path().join("\u{03A3}X").exists());
        assert!(!dir.path().join("\u{03C2}x").exists());
    }

    #[test] // spec: ARCH-027, ARCH-097
    fn folder_key_strips_prefixes_case_and_trailing_separators() {
        assert_eq!(folder_key(Path::new(r"\\?\C:\Ws\")), r"c:\ws");
        assert_eq!(folder_key(Path::new(r"c:\ws")), r"c:\ws");
        assert_eq!(folder_key(Path::new("C:/Ws//")), r"c:\ws");
        // UNC spellings go through the pure half: canonicalising `\\srv\share` would look the
        // server up on the network, and tests use no network.
        assert_eq!(
            spelling_key(Path::new(r"\\?\UNC\srv\share\x")),
            r"\\srv\share\x"
        );
        assert_eq!(spelling_key(Path::new(r"\\srv\share\X\")), r"\\srv\share\x");
        // Unicode lowercase, not just ASCII (a folder that doesn't exist: the key keeps the
        // spelling given, lowercased).
        assert_eq!(
            folder_key(Path::new(r"\\?\C:\NO SUCH\ÜNÏCÖDÉ SPACE")),
            r"c:\no such\ünïcödé space"
        );
    }

    /// Drive letters, tested through the pure half so that no drive is looked up: a letter that
    /// is unmapped, a network drive or a `subst` drive would answer slowly or differently.
    #[test] // spec: ARCH-027, ARCH-097
    fn folder_key_handles_drive_letters() {
        for (given, key) in [
            (r"Z:\", r"z:\"),
            (r"z:\", r"z:\"),
            (r"\\?\Z:\", r"z:\"),
            ("Z:", r"z:\"),
            ("Z:/", r"z:\"),
            (r"\\?\Z:", r"z:\"),
            (r"Z:\\", r"z:\"),
            (r"Z:\NO SUCH\ÜNÏCÖDÉ SPACE", r"z:\no such\ünïcödé space"),
            (r"\\?\z:\No Such\", r"z:\no such"),
            ("Z:/No Such/Deep/", r"z:\no such\deep"),
        ] {
            assert_eq!(spelling_key(Path::new(given)), key, "{given}");
        }
        // Two drives are two keys.
        assert_ne!(
            spelling_key(Path::new(r"A:\x")),
            spelling_key(Path::new(r"B:\x"))
        );
        // The system drive's root exists on every machine (its letter is not asserted):
        // however it is spelled, one key, in lower case, ending in `:\`.
        let drive = std::env::var("SystemDrive").expect("SystemDrive is set");
        let root = format!(r"{drive}\");
        let key = folder_key(Path::new(&root));
        assert_eq!(key, format!(r"{}\", drive.to_lowercase()));
        assert_eq!(folder_key(Path::new(&format!(r"\\?\{root}"))), key);
        assert_eq!(folder_key(Path::new(&format!("{drive}/"))), key);
    }

    #[test] // spec: ARCH-097
    fn strip_verbatim_keeps_case() {
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\C:\Ünïcödé space\Ws")),
            PathBuf::from(r"C:\Ünïcödé space\Ws")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"\\?\UNC\srv\share\X")),
            PathBuf::from(r"\\srv\share\X")
        );
        assert_eq!(
            strip_verbatim(Path::new(r"C:\Plain\Ws")),
            PathBuf::from(r"C:\Plain\Ws")
        );
    }

    /// [`may_hand_on`] with a drive of `kind` and the folders `folders`.
    fn judged(path: &str, kind: DriveKind, folders: &[&str]) -> bool {
        may_hand_on(
            path,
            |_| kind,
            || folders.iter().map(PathBuf::from).collect(),
        )
    }

    /// [`may_hand_on`] where neither the drive nor the folders may be asked.
    fn judged_unasked(path: &str) -> bool {
        may_hand_on(
            path,
            |_| panic!("{path}: no drive is asked"),
            || panic!("{path}: no folder is read"),
        )
    }

    /// A workspace on a share, as the core registers one (also for a mapped drive).
    const SHARE_WS: &str = r"\\server\share\ws";

    #[test] // spec: APP-020, APP-021, CORE-146
    fn may_hand_on_judges_text_alone_where_it_can() {
        // Relative paths: yes, with nothing asked.
        for relative in [
            "projects/sketchbook/x.png",
            r"projects\sketchbook\x.png",
            "x.png",
            r"art\a.png",
            r".\art\a.png",
            r"..\art\a.png",
            "@candidate/r_0123456789abcdef/t.png",
        ] {
            assert!(judged_unasked(relative), "{relative}");
        }
        // Spellings Windows takes as absolute that aren't drive or network paths, a `:` past a
        // drive path's own, and a drive "letter" that isn't ASCII A to Z: no, with nothing asked.
        for odd in [
            r"\??\UNC\host\share\x.png",
            "/??/UNC/host/share/x.png",
            r"\??\Z:\x.png",
            r"\??\unc\HOST\share\x.png",
            "Z:x.png",
            "z:x.png",
            "Z:",
            r"\\?\UNC\host\share\x.png",
            "//?/UNC/host/share/x.png",
            r"\\?\UNC\server\share\ws\a.png",
            r"\\?\C:\x.png",
            r"\\.\C:\x.png",
            r"//./c:/x.png",
            r"\/?\C:\x.png",
            r"\a\b",
            "/a/b",
            "ab:c.png",
            r"x\Z:\a.png",
            r".\Z:\a.png",
            r"x\Z:a.png",
            "x/Z:/a.png",
            r"C:\x\Z:\a.png",
            r"C:\Z:a.png",
            "C:/x/../Z:/a.png",
            r"C:\a.png:stream",
            r"DOC:\x\Z:\a.png",
            r"\\server\share\ws\Z:\a.png",
            r"é:\x.png",
            r"1:\x.png",
            "Ω:/x.png",
            r"::\x.png",
            // `\\.\` with no colon: refused by its prefix, not by the colon rule.
            r"\\.\pipe\x",
            r"\\.\GLOBALROOT\Device\x",
            r"\\.\UNC\server.invalid\share\x",
            "//./UNC/server.invalid/share/x",
            // A ref form is the app's to tell; as a path its colon refuses it.
            "lil://0123456789abcdef/sketchbook/chr_paper_crane",
            "doc:0123/part",
        ] {
            assert!(!judged_unasked(odd), "{odd}");
        }
    }

    #[test] // spec: APP-020, APP-021, CORE-146
    fn may_hand_on_refuses_a_device_name_in_any_part() {
        // Refused before anything is asked, in a relative path or a drive path alike.
        for device in [
            "CON",
            "nul",
            "LPT1",
            "com1.txt",
            "NUL.",
            "aux .png",
            r"projects\LPT1",
            "projects/sketchbook/prn.png",
            r"C:\x\LPT1",
            r"C:\CON",
            "C:/x/Com9/a.png",
            "CONIN$",
            "conout$ .",
            r"C:\x\CONOUT$",
            "nul.tar.gz",
            "COM0",
            "lpt0.log",
            "COM\u{b9}",
            "lpt\u{b3}.png",
            r"\\server\share\ws\NUL",
        ] {
            assert!(device.split(['\\', '/']).any(is_device_name), "{device}");
            assert!(!judged_unasked(device), "{device}");
        }
        // Names that only look like one pass, as far as the rest of the rule allows.
        for name in [
            "console.png",
            r"nullable\a.png",
            "COM10",
            "lpt.png",
            "CONIN",
            "conout$.txt",
            "com",
        ] {
            assert!(judged_unasked(name), "{name}");
        }
        assert!(judged(r"C:\x\prn1.png", DriveKind::Fixed, &[]));
        assert!(judged(r"C:\x\LPT10\a.png", DriveKind::Fixed, &[]));
    }

    #[test] // spec: APP-020, APP-021, CORE-146
    fn is_inside_refuses_a_device_namespace_target() {
        // Even under a folder spelled the same way: `\\.\` is never a share.
        for (target, folder) in [
            (r"\\.\pipe\x", r"\\.\pipe"),
            (r"\\.\GLOBALROOT\Device\x", r"\\.\GLOBALROOT\Device"),
            (
                r"\\.\UNC\server.invalid\share\x",
                r"\\.\UNC\server.invalid\share",
            ),
        ] {
            assert!(!is_inside(target, folder), "{target} in {folder}");
            assert!(!judged(target, DriveKind::Fixed, &[folder]), "{target}");
        }
    }

    #[test] // spec: APP-020, APP-021, CORE-146
    fn may_hand_on_judges_a_drive_path_by_its_drive_s_kind() {
        // Asked once, for its own letter, and no folder is read.
        let asked = std::cell::RefCell::new(Vec::new());
        assert!(may_hand_on(
            "c:/art/crane.png",
            |l| {
                asked.borrow_mut().push(l);
                DriveKind::Fixed
            },
            || panic!("no folder is read for a drive path"),
        ));
        assert_eq!(*asked.borrow(), ['c']);
        for (kind, passes) in [
            (DriveKind::Fixed, true),
            (DriveKind::Removable, true),
            (DriveKind::CdRom, true),
            (DriveKind::RamDisk, true),
            (DriveKind::Remote, false),
            (DriveKind::Unknown, false),
            (DriveKind::NoRootDir, false),
        ] {
            for path in [r"Z:\art\crane.png", "z:/Art/crane.png", r"Z:\ws\..\a.png"] {
                let count = std::cell::Cell::new(0);
                let answer = may_hand_on(
                    path,
                    |_| {
                        count.set(count.get() + 1);
                        kind
                    },
                    || panic!("{path}: no folder is read for a drive path"),
                );
                assert_eq!(answer, passes, "{path} on {kind:?}");
                assert_eq!(count.get(), 1, "{path}: the drive is asked once");
            }
        }
        // A mapped drive is refused even when its share holds a folder given: that folder is
        // known by its network name, and a drive letter's isn't looked up.
        assert!(!may_hand_on(
            r"Z:\ws\a.png",
            |_| DriveKind::Remote,
            || panic!("no folder is read for a drive path"),
        ));
        assert!(!judged(
            r"Z:\ws\a.png",
            DriveKind::Remote,
            &[SHARE_WS, r"Z:\ws"]
        ));
    }

    #[test] // spec: APP-020, APP-021, CORE-146
    fn may_hand_on_admits_a_network_path_only_inside_a_folder_given() {
        let folders = [SHARE_WS, r"\\server\other\"];
        for inside in [
            r"\\server\share\ws\projects\sketchbook\a.png",
            r"\\Server\SHARE\Ws\projects\a.png",
            "//server/share/ws/projects/a.png",
            "//SERVER/Share/WS/a.png",
            r"\/server\share/ws\a.png",
            r"\\server\share\ws",
            r"\\server\share\ws\",
            "//server/share/ws/",
            r"\\server\other\a.png",
        ] {
            let read = std::cell::Cell::new(0);
            let answer = may_hand_on(
                inside,
                |_| panic!("{inside}: no drive is asked for a network path"),
                || {
                    read.set(read.get() + 1);
                    folders.iter().map(PathBuf::from).collect()
                },
            );
            assert!(answer, "{inside}");
            assert_eq!(read.get(), 1, "{inside}: the folders are read once");
        }
        for outside in [
            r"\\server\share\ws2\a.png",
            r"\\server\share\w",
            r"\\server\share\ws\..\x",
            r"\\server\share\ws\.\a.png",
            r"\\server\share\ws\projects\..\..\x.png",
            "//server/share/ws/../x.png",
            r"\\other\share\ws\a.png",
            r"\\host\share\x.png",
            "//host/share/x.png",
            r"\/host\share/x.png",
            r"\\server\share\elsewhere\x.png",
            "//server/share/x.png",
        ] {
            assert!(!judged(outside, DriveKind::Fixed, &folders), "{outside}");
        }
        // No folder given: no network path passes.
        for path in [
            r"\\server\share\ws\a.png",
            "//server/share/ws",
            r"\\host\share\x.png",
        ] {
            assert!(!judged(path, DriveKind::Fixed, &[]), "{path}");
        }
        // A folder that is only a separator, or a server alone, admits nothing; a share does.
        for folder in [
            r"\",
            "/",
            r"\\server",
            r"\\server\",
            "//server",
            "//server/",
            r"\\\server\share",
            "",
        ] {
            assert!(
                !judged(r"\\server\share\a.png", DriveKind::Fixed, &[folder]),
                "{folder:?}"
            );
        }
        for folder in [r"\\server\share", r"\\server\share\", "//SERVER/Share"] {
            assert!(
                judged(r"\\server\share\a.png", DriveKind::Fixed, &[folder]),
                "{folder}"
            );
        }
    }

    /// A junction compares equal to its target: `mklink /J` in a temp folder, run through
    /// `%ComSpec%` with relative names so no quoting is involved.
    #[test] // spec: ARCH-027
    fn folder_key_resolves_a_junction_to_its_target() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("target")).unwrap();
        let comspec = std::env::var_os("ComSpec").expect("ComSpec is set");
        let args: Vec<&OsStr> = ["/c", "mklink", "/J", "link", "target"]
            .iter()
            .map(OsStr::new)
            .collect();
        let out = run_hidden(
            Path::new(&comspec),
            &args,
            dir.path(),
            &[],
            Duration::from_secs(60),
        )
        .unwrap();
        assert_eq!(out.code, Some(0), "{out:?}");
        let link = dir.path().join("link");
        let target = dir.path().join("target");
        assert!(link.is_dir());
        assert_eq!(folder_key(&link), folder_key(&target));
        assert_ne!(folder_key(&link), folder_key(dir.path()));
        // A folder that doesn't exist yet compares like its existing parent: through the
        // junction it is the same folder below the target.
        assert_eq!(
            folder_key(&link.join("Ünïcödé new").join("Deeper")),
            folder_key(&target.join("ünïcödé NEW").join("deeper"))
        );
        assert!(!target.join("Ünïcödé new").exists());
        // The junction itself is removed, never its target's contents.
        std::fs::remove_dir(&link).unwrap();
    }
}
