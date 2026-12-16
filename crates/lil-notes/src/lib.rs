//! Point and note (§6.10, Appendix K): the note model, its store in local data and repo-relative
//! source paths. Qt-free: `lil_qt` wraps it for QML, and `lil` uses it for `lil note` and
//! `lil dev notes`.
//!
//! - [`note`]: `note.json` v1, the note's id, kinds, sizes and states, and the table of moves;
//! - [`store`]: the note folders under `Env::dev_notes_dir()` and `state.json` (QA-094);
//! - [`paths`]: QML source URLs to repo-relative paths (P4e-R4);
//! - [`scrub`]: ARCH-121's substitution for what a note captures from the app.

pub mod note;
pub mod paths;
pub mod scrub;
pub mod store;

pub use note::{
    BuildStamp, Kind, LOCK_TIMEOUT, LOCKED, Note, NoteError, NoteId, Pick, Recent, RectPx, Size,
    SourceLoc, State, WindowShot, app_may_move, move_allowed,
};
pub use paths::repo_path;
pub use scrub::{Scrubber, Terms};
pub use store::{StateRecord, Store, Summary};

/// The crate's result type.
pub type Result<T> = std::result::Result<T, NoteError>;
