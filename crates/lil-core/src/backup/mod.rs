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

pub mod drive;
pub mod restic;
pub mod secret;
pub mod stage;
