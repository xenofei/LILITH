//! The pinned backup tool's check against links (OPS-049; Appendix L "The pinned tool"): a
//! restic.exe that is itself a link, or that lies under a junction from the tools root down, is
//! refused; a junction above the tools root is followed, and restic is then started by the
//! file's canonical path. Everything is made in a temporary folder.

use std::path::Path;

use lil_core::backup::pin::{self, ExeState, Pin};
use lil_testkit::files::write_file;

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)] // the test's own links
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target)
        .unwrap_or_else(|e| panic!("cannot create a junction at {}: {e}", link.display()));
}

/// A junctioned tools root, or a junctioned folder below it, is refused in the link's words.
#[test] // spec: OPS-049
fn a_junction_from_the_tools_root_down_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    write_file(&real.join("restic.exe"), b"pinned");
    let pin = Pin::for_tests_of_file(&real.join("restic.exe"));

    // The tools root itself is a junction.
    let tools = dir.path().join("a").join("tools");
    lil_core::store::fsops::ensure_dir(&dir.path().join("a")).unwrap();
    junction(&tools, &real);
    assert_eq!(
        pin::check(&tools.join("restic.exe"), &pin),
        ExeState::Linked
    );

    // A folder below the tools root is a junction.
    let below = dir.path().join("b").join("tools").join("restic");
    lil_core::store::fsops::ensure_dir(below.parent().unwrap()).unwrap();
    junction(&below, &real);
    assert_eq!(
        pin::check(&below.join("restic.exe"), &pin),
        ExeState::Linked
    );

    // Its own folder is a junction, with no tools root above it.
    let own = dir.path().join("c");
    junction(&own, &real);
    assert_eq!(pin::check(&own.join("restic.exe"), &pin), ExeState::Linked);

    assert_eq!(
        pin::LINKED,
        "restic.exe is reached through a link, so it isn't run; reinstall LILITH, or run lil \
         dev fetch-tools in a development checkout"
    );
}

/// A junction above the tools root (a checkout under a junction) is allowed: the file is held
/// and started by its canonical path.
#[test] // spec: OPS-049
fn a_junction_above_the_tools_root_is_allowed() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    let exe = real
        .join("build")
        .join("tools")
        .join("restic")
        .join("restic.exe");
    write_file(&exe, b"pinned");
    let pin = Pin::for_tests_of_file(&exe);
    let above = dir.path().join("checkout");
    junction(&above, &real);
    let through = above
        .join("build")
        .join("tools")
        .join("restic")
        .join("restic.exe");
    let held = pin::hold(&through, &pin).expect("a junction above the tools root is followed");
    let canonical = lil_platform::paths::strip_verbatim(&std::fs::canonicalize(&exe).unwrap());
    assert_eq!(held.path(), canonical);
    assert!(
        !held.path().starts_with(&above),
        "{}",
        held.path().display()
    );
}

/// While restic.exe is held, neither its tools folder nor the folder above can be renamed, so
/// the canonical path restic is started by can't change; once it is let go both can.
#[test] // spec: OPS-049
#[allow(clippy::disallowed_methods)] // the test's own renames
fn a_held_restic_exe_keeps_its_folders_from_being_renamed() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("current");
    let tools = parent.join("tools");
    let exe = tools.join("restic.exe");
    write_file(&exe, b"pinned");
    let pin = Pin::for_tests_of_file(&exe);
    let held = pin::hold(&exe, &pin).expect("the pinned file");
    let moved_tools = parent.join("tools-moved");
    let moved_parent = dir.path().join("current-moved");
    assert!(
        std::fs::rename(&tools, &moved_tools).is_err(),
        "the tools folder was renamed while restic.exe was held"
    );
    assert!(
        std::fs::rename(&parent, &moved_parent).is_err(),
        "the folder above was renamed while restic.exe was held"
    );
    drop(held);
    std::fs::rename(&tools, &moved_tools).unwrap();
    std::fs::rename(&parent, &moved_parent).unwrap();
}

/// restic.exe that is itself a symbolic link is refused. Making one needs the symbolic-link
/// privilege (or Developer Mode): without it (error 1314) the case is skipped and says so, but
/// never under `CI`, where the runner must allow it; any other error fails.
#[test] // spec: OPS-049
fn a_restic_exe_that_is_a_symbolic_link_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.exe");
    write_file(&real, b"pinned");
    let pin = Pin::for_tests_of_file(&real);
    let tools = dir.path().join("tools");
    lil_core::store::fsops::ensure_dir(&tools).unwrap();
    let link = tools.join("restic.exe");
    match std::os::windows::fs::symlink_file(&real, &link) {
        Ok(()) => {}
        Err(e) if e.raw_os_error() == Some(1314) && std::env::var_os("CI").is_none() => {
            eprintln!(
                "skipped: a symbolic link can't be made without the symbolic-link privilege or \
                 Developer Mode ({e})"
            );
            return;
        }
        Err(e) if e.raw_os_error() == Some(1314) => panic!(
            "CI must run this case: give the runner the symbolic-link privilege or Developer \
             Mode ({e})"
        ),
        Err(e) => panic!("cannot create a symbolic link: {e}"),
    }
    assert_eq!(pin::check(&link, &pin), ExeState::Linked);
}

/// Another file renamed over `target`, as a swap of the exe would be.
#[allow(clippy::disallowed_methods)] // the test's own files, to show the swap is refused
fn rename_over(target: &Path, other: &Path, backup: &Path) -> std::io::Result<()> {
    lil_platform::fs::replace_file(target, other, backup)
}

/// While the checked handle is held, the pinned exe can't be written, swapped or deleted;
/// another reader (as Windows is when it starts the exe) is let in.
#[test] // spec: OPS-049
fn while_the_checked_handle_is_held_the_exe_cant_be_written_swapped_or_deleted() {
    use lil_core::store::fsops::{append_line_locked, remove_file};
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("restic.exe");
    write_file(&exe, b"pinned");
    let pin = Pin::for_tests_of_file(&exe);
    let held = pin::hold(&exe, &pin).expect("the pinned file");
    // Another file renamed over it, a write into it and a delete are all refused.
    let other = dir.path().join("other.exe");
    write_file(&other, b"swapped");
    assert!(rename_over(&exe, &other, &dir.path().join("old.exe")).is_err());
    assert!(append_line_locked(&exe, "more").is_err());
    assert!(remove_file(&exe).is_err());
    assert_eq!(pin::check(&exe, &pin), ExeState::Matches);
    drop(held);
    // Let go, the same swap goes through, and the check then catches it.
    rename_over(&exe, &other, &dir.path().join("old.exe")).unwrap();
    assert_eq!(pin::check(&exe, &pin), ExeState::Mismatch);
}
