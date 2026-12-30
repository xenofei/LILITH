//! The README beside the repositories on a backup drive (OPS-050; Appendix L "The README on the
//! drive"): how to restore with restic alone, for a day without LILITH. It is made of nothing
//! but these words and the pinned restic's version, so it can hold no password and no name.
//!
//! A run writes it once its backup is saved ([`super::run`]). One that is there already, a
//! changed one too, is never replaced.

use std::io;
use std::path::Path;

use super::pin::Pin;
use crate::store::{FailPoints, fsops};

/// The README's name in the drive's `LILITH-Backups` folder.
pub const README_FILE: &str = "README.txt";

/// The name its bytes are written under before it gets its own.
const README_TEMP: &str = ".README.txt.tmp";

/// The README's lines; `<version>` is the pinned restic's.
const LINES: &[&str] = &[
    "LILITH backups",
    "",
    "The folders here are restic backups. LILITH makes and restores them, but you don't need LILITH",
    "to get your work back. restic is free: https://restic.net. These were made with restic <version>.",
    "",
    "You need the password on your recovery sheet. Type it in capitals, without the spaces.",
    "",
    "1. List the backups. <folder> is the folder beside this file, and E: stands for this drive.",
    r#"     restic -r "E:\LILITH-Backups\<folder>" snapshots"#,
    "2. Restore one into an empty folder. <id> is the backup's ID from the list.",
    r#"     restic -r "E:\LILITH-Backups\<folder>" restore <id> --target "C:\restored""#,
    r"3. The files are now under C:\restored, in the folders they had on the old PC, starting with the",
    "   drive's letter as a folder.",
    r"   restic may end with 'Access is denied' for C\Users and 'There were 1 errors'. Your files are",
    "   there all the same. On another PC, Windows may ask before it opens the folder with your old",
    "   user name: choose Continue.",
    "",
    "Some files are not in their usual place yet: project records, settings, logs and databases.",
    "They are in the folder named backup-stage. The file stage-map.json in it says where each belongs:",
    r#"  - "roots" gives the folder that each name in < > stands for."#,
    r#"  - In "items", copy each "staged" file from backup-stage to its "restores_to" place."#,
    r#"  - An item with "live" is already in its place."#,
];

/// The README as it is written: [`LINES`] with restic's version and CRLF line ends.
fn text() -> String {
    let words: String = LINES.iter().flat_map(|line| [line, "\r\n"]).collect();
    words.replace("<version>", &Pin::compiled().version)
}

/// Writes the README into `root`, a drive's `LILITH-Backups` folder, unless one is there. It
/// blocks.
///
/// # Errors
/// It can't be written, or `root` isn't there (the drive went): the folder is never made here,
/// so nothing is left on another drive that got its letter.
pub fn write_if_absent(root: &Path, fp: &FailPoints) -> io::Result<()> {
    let readme = root.join(README_FILE);
    if there(&readme)? {
        return Ok(());
    }
    if !there(root)? {
        return Err(io::ErrorKind::NotFound.into());
    }
    // What a stop of the core in the middle of an earlier write left.
    match fsops::remove_file(&root.join(README_TEMP)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    match fsops::write_new_file(&readme, README_TEMP, text().as_bytes(), fp) {
        // One was put there meanwhile.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && there(&readme)? => Ok(()),
        written => written,
    }
}

/// Whether anything is at `path`.
fn there(path: &Path) -> io::Result<bool> {
    lil_platform::fs::long_path(path).try_exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(root: &Path) -> Vec<String> {
        std::fs::read_dir(root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// The words are Appendix L's, line by line, in ASCII.
    #[test] // spec: OPS-050
    fn the_readme_reads_as_the_appendix() {
        let spec = include_str!("../../../../docs/superpowers/specs/2026-10-12-lilith-design.md");
        let mut words = String::new();
        for line in LINES {
            words.push_str(if line.is_empty() { "" } else { "  " });
            words.push_str(line);
            words.push('\n');
        }
        assert!(spec.replace("\r\n", "\n").contains(&words), "{words}");
        assert!(text().is_ascii());
        assert!(!text().contains("<version>"));
    }

    /// Only the README is left, also after a write that was cut short before; a write that
    /// fails leaves nothing, and a folder that isn't there is never made.
    #[test] // spec: OPS-050
    fn it_is_written_whole_or_not_at_all() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("LILITH-Backups");
        let none = FailPoints::none();
        assert_eq!(
            write_if_absent(&root, &none).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        assert!(!root.exists());

        fsops::ensure_dir(&root).unwrap();
        fsops::write_temp(&root, README_TEMP, b"half", &none).unwrap();
        let failing = FailPoints::parse("store.write_temp=io").unwrap();
        write_if_absent(&root, &failing).unwrap_err();
        assert_eq!(names(&root), Vec::<String>::new());

        fsops::write_temp(&root, README_TEMP, b"half", &none).unwrap();
        write_if_absent(&root, &none).unwrap();
        assert_eq!(names(&root), [README_FILE]);
        assert_eq!(
            std::fs::read_to_string(root.join(README_FILE)).unwrap(),
            text()
        );
    }
}
