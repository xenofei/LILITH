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

/// restic.exe that is itself a symbolic link is refused. Making one needs the symbolic-link
/// privilege (or Developer Mode); without it the case is skipped and says so.
#[test] // spec: OPS-049
fn a_restic_exe_that_is_a_symbolic_link_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real.exe");
    write_file(&real, b"pinned");
    let pin = Pin::for_tests_of_file(&real);
    let tools = dir.path().join("tools");
    lil_core::store::fsops::ensure_dir(&tools).unwrap();
    let link = tools.join("restic.exe");
    if let Err(e) = std::os::windows::fs::symlink_file(&real, &link) {
        eprintln!(
            "skipped: a symbolic link can't be made without the symbolic-link privilege or \
             Developer Mode ({e})"
        );
        return;
    }
    assert_eq!(pin::check(&link, &pin), ExeState::Linked);
}
