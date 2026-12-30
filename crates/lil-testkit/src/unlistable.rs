//! `Unlistable`: a folder nobody can list, as one of another account's is.
//!
//! A deny entry alone doesn't do it everywhere: an administrator's process with the backup
//! privilege on lists a folder whatever its ACL says, and MSYS2's `bash` (the shell of the CI
//! jobs) turns that privilege on for all it starts. So this test process turns it off first.

use std::path::{Path, PathBuf};
use std::process::Command;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_BACKUP_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_PRIVILEGES_ATTRIBUTES,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Keeps a folder from being listed until dropped (module docs).
pub struct Unlistable(PathBuf);

impl Unlistable {
    /// Denies everyone the listing of `dir`: to this process, and to what it starts from now on.
    ///
    /// # Panics
    /// If `icacls` fails, or `dir` can be listed all the same.
    pub fn new(dir: &Path) -> Unlistable {
        turn_backup_privilege_off();
        icacls(dir, &["/deny", "*S-1-1-0:(RD)"]);
        let made = Unlistable(dir.to_path_buf());
        assert!(
            std::fs::read_dir(dir).is_err(),
            "{} is listed",
            dir.display()
        );
        made
    }
}

impl Drop for Unlistable {
    fn drop(&mut self) {
        icacls(&self.0, &["/remove:d", "*S-1-1-0"]);
    }
}

/// Turns the backup privilege of this process off; nothing to do where its token has none.
fn turn_backup_privilege_off() {
    // SAFETY: every pointer is to a local that outlives its call, and the token is closed once.
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token)
            .expect("OpenProcessToken");
        let mut off = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Attributes: TOKEN_PRIVILEGES_ATTRIBUTES(0),
                ..Default::default()
            }],
        };
        LookupPrivilegeValueW(None, SE_BACKUP_NAME, &mut off.Privileges[0].Luid)
            .expect("LookupPrivilegeValueW");
        AdjustTokenPrivileges(token, false, Some(&raw const off), 0, None, None)
            .expect("AdjustTokenPrivileges");
        CloseHandle(token).expect("CloseHandle");
    }
}

fn icacls(dir: &Path, args: &[&str]) {
    let out = Command::new("icacls")
        .arg(dir)
        .args(args)
        .output()
        .expect("icacls");
    assert!(out.status.success(), "icacls {}: {out:?}", dir.display());
}
