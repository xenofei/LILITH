//! Backups (§7.4; Appendix L): restic backups to a drive, its destinations, restore, and the
//! idle-time integrity pass (OPS-109). A CORE-014 module whose tools declare the module
//! `backup`, which isn't a project module ID, so they are always callable and never suggested
//! (CORE-058).
//!
//! - [`drive`]: finding a drive destination by identity (volume GUID and marker file, never a
//!   drive letter, OPS-051) and the drives that could become one (OPS-061, OPS-062).

pub mod drive;
