//! Point and note (§6.10, Appendix K): the note model, its store in local data and repo-relative
//! source paths. Qt-free: `lil_qt` wraps it for QML, and `lil` uses it for `lil note` and
//! `lil dev notes`.
//!
//! - [`note`]: `note.json` v1, the note's id, kinds, sizes and states, and the table of moves;
//! - [`store`]: the note folders under `Env::dev_notes_dir()` and `state.json` (QA-094);
//! - [`paths`]: QML source URLs to repo-relative paths (P4e-R4);
//! - [`scrub`]: ARCH-121's substitution for what a note captures from the app;
//! - [`size`]: the size a note box suggests (QA-092);
//! - [`limits`]: the small-run limits and the check of a run's diff (QA-095, P4e-R7);
//! - [`claude`]: the pinned `claude` arguments, its help check and its events (P4e-R12);
//! - [`runner`]: `lil dev notes work`, the runner of small notes (QA-095);
//! - [`checks`]: "Run checks", the owner's request to run a proposed note's suites and make its
//!   before and after pictures, and `run/checks.json` (QA-096, P4e-R13);
//! - [`masked_diff`]: the masked diff of a changed checkout git file;
//! - [`land`]: `lil dev notes land`, which lands an approved small note onto a branch;
//! - [`cli`]: `lil dev notes` (`work`, `list`, `mark`, `check`, `land`, `accept-checkout-git`,
//!   `accept-claude-help` and `restricted-check`);
//! - [`restricted_check`]: `lil dev notes restricted-check`, the direct test of the runner's
//!   confinement;
//! - [`run_files`]: a note's files for the Point and note panel, checked, and its run's progress
//!   in words (QA-096);
//! - [`change_view`]: the change the panel shows, read whole from git with every hidden
//!   character shown by its code (QA-096, P4e-R13).

pub mod change_view;
pub mod checks;
pub mod claude;
pub mod cli;
mod guarded;
pub mod land;
pub mod limits;
pub mod masked_diff;
pub mod note;
pub mod paths;
pub mod restricted_check;
pub mod run_files;
pub mod runner;
pub mod scrub;
pub mod size;
pub mod store;

pub use note::{
    BUSY, BuildStamp, CHECKOUT_CHANGED, CLAUDE_UNSUPPORTED, Kind, LIL_TEXT, LOCK_TIMEOUT, LOCKED,
    NO_SOURCE, NOTE_RESTORED, Note, NoteError, NoteId, Pick, Recent, RectPx, Size, SourceLoc,
    State, WindowShot, app_may_move, move_allowed,
};
pub use paths::repo_path;
pub use run_files::{RunPicture, run_log_words};
pub use scrub::{Scrubber, Terms};
pub use size::suggest_size;
pub use store::{ReplyLine, StateRecord, Store, Summary};

/// The crate's result type.
pub type Result<T> = std::result::Result<T, NoteError>;
