//! Backups (§7.4; Appendix L): restic backups to a drive, its destinations, restore, and the
//! idle-time integrity pass (OPS-109). A CORE-014 module whose tools declare the module
//! `backup`, which isn't a project module ID, so they are always callable and never suggested
//! (CORE-058).
//!
//! - [`drive`]: finding a drive destination by identity (volume GUID and marker file, never a
//!   drive letter, OPS-051) and the drives that could become one (OPS-061, OPS-062).
//! - [`restic`]: the restic runner, the only code that starts restic (OPS-049), and how its
//!   messages and exit codes map (OPS-076, OPS-081).
//! - [`secret`]: the repository password, the secret store (Credential Manager, or memory on a
//!   test channel), and the guard that answers `backup/password` only to a restic the core
//!   started for an open operation (OPS-050).
//! - [`stage`]: phase 1 of a run, the stage folder and `stage-map.json` made while the core's
//!   writes are paused (OPS-074), and the overlay a whole-workspace restore puts it back with
//!   (OPS-075, OPS-087).
//! - [`records`]: the destination records in `suite.toml`, and what runs learn about each in the
//!   suite `state.db` (Appendix L "Destination record").
//! - [`exclude`]: what a backup leaves out (OPS-071, OPS-072).
//! - [`run`]: a whole run, from the checks before restic to the record of its end (OPS-074 to
//!   OPS-076).
//! - [`retention`]: what follows a run in the drive's repository: retention, prune and the
//!   monthly check (OPS-080, OPS-081).
//! - [`status`]: the state every status line is built from (`backup.status`, APP-134).
//! - [`adding`]: what a `backup.destination_add` that failed part way removes from the drive.
//! - [`restore`]: a `backup.restore`: what it takes from a backup, the checks before restic runs,
//!   the verification and the overlay of what came back, and the local data folder of a restored
//!   workspace (OPS-075, OPS-087).
//!
//! **One run at a time** ([`BackupLock`]): the core holds one lock for a run, whichever caller
//! started it, so a run from `lil` and one from the app exclude each other, and Sync (OPS-037)
//! takes the same lock when it is built. A run that finds it held is refused at once with
//! `backup.busy` (Appendix L).

use std::sync::Arc;

use lil_platform::Env;
use tokio::sync::{Mutex, OwnedMutexGuard};

pub mod adding;
pub mod drive;
pub mod exclude;
pub mod records;
pub mod restic;
pub mod restore;
pub mod retention;
pub mod run;
pub mod secret;
pub mod stage;
pub mod status;

/// The core's one lock for a backup run (module docs): what a run holds from its first check
/// to its record, and what Sync will hold, so the two never overlap.
#[derive(Debug, Default)]
pub struct BackupLock {
    held: Arc<Mutex<()>>,
}

impl BackupLock {
    pub fn new() -> Arc<BackupLock> {
        Arc::new(BackupLock::default())
    }

    /// The lock, when nothing holds it; `None` (`backup.busy`) when a run, or Sync, does.
    pub fn try_take(&self) -> Option<BackupGuard> {
        self.held
            .clone()
            .try_lock_owned()
            .ok()
            .map(|guard| BackupGuard(Arc::new(guard)))
    }

    /// The lock, once whatever holds it lets it go.
    pub async fn take(&self) -> BackupGuard {
        BackupGuard(Arc::new(self.held.clone().lock_owned().await))
    }

    /// Whether a run (or Sync) holds it now.
    pub fn is_held(&self) -> bool {
        self.held.try_lock().is_err()
    }
}

/// The held [`BackupLock`]: it is let go when the last clone is dropped, so a task a run
/// starts keeps the lock until that task ends, even when the run's caller has stopped waiting.
#[derive(Debug, Clone)]
pub struct BackupGuard(#[allow(dead_code)] Arc<OwnedMutexGuard<()>>);

/// What every backup operation of one core shares: the operations that run restic and the
/// guard on their password ([`secret::Operations`]), the secret store, and the [`BackupLock`].
#[derive(Debug, Clone)]
pub struct Shared {
    pub operations: Arc<secret::Operations>,
    pub secrets: Arc<dyn secret::Store>,
    pub lock: Arc<BackupLock>,
}

impl Shared {
    /// New operations and lock, and `env`'s secret store ([`secret::store_for`]: in memory on a
    /// test channel, so no test core reaches Credential Manager, OPS-090).
    pub fn for_env(env: &Env) -> Shared {
        Shared {
            operations: secret::Operations::new(),
            secrets: secret::store_for(env),
            lock: BackupLock::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One holder at a time: a second take is refused while the first, or any clone of it, is
    /// held, and succeeds once every clone is gone.
    #[test] // spec: OPS-074
    fn the_lock_has_one_holder_and_its_clones_keep_it() {
        let lock = BackupLock::new();
        let first = lock.try_take().expect("free");
        assert!(lock.is_held());
        assert!(lock.try_take().is_none());
        let clone = first.clone();
        drop(first);
        assert!(lock.try_take().is_none(), "a clone still holds it");
        drop(clone);
        assert!(!lock.is_held());
        assert!(lock.try_take().is_some());
    }
}
