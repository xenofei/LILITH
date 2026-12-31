//! The store: the only module in `lil-core` allowed to write files (ARCH-112, QA-024), and the
//! workspace write path (ARCH-002, ARCH-074, ARCH-075, ARCH-078, ARCH-080, ARCH-081; CORE-014).
//!
//! - [`write`]: [`Store`], the hash-checked atomic write, edits, manifest `locks`, recovery and
//!   errors;
//! - [`order`]: [`Store::commit`] in the ARCH-075 order, the orphan list and run ids;
//! - [`versions`]: the per-asset version lock, sealed read-only versions and legacy folders;
//! - [`orphan_list`]: what is said of the orphans, and a handle given back with files in it;
//! - [`put_back`]: an orphan put back where its open run recorded it, and the undo (CORE-038);
//! - [`trash`]: trash entries with restore records, the 30-day purge and rejected-run
//!   retention;
//! - [`personal`]: the personal resource folder and its own trash (`resources`);
//! - [`logs`]: the locked per-machine monthly append logs;
//! - [`staging`]: staging handles;
//! - [`suite_toml`]: `suite.toml` writes (the core is the file's only writer, CORE-007);
//! - [`git_config`]: [`Store::git`], the core's only `git` runner (the repository-config reads
//!   and writes of `workspace.doctor`, CORE-040; with no workspace, the diagnostics check
//!   `git_floor`'s version reads, OPS-006);
//! - [`paths`]: workspace-relative paths and the paths the store never writes;
//! - [`failpoints`]: the test-channel fail points (QA-066);
//! - [`fsops`]: every file-mutating call of the crate, one
//!   `#[allow(clippy::disallowed_methods)]` per function (enforced by
//!   `crates/lil-testkit/tests/single_write_allowance.rs`). SQLite creating and writing its own
//!   database files, and the log setup (`lil_platform::logs`) writing and pruning its own
//!   `<process>.<YYYY-MM-DD>.log` files (with `main.rs`'s one call that removes the retired
//!   `core.<date>.log` files once they are 14 days old), are not `lil-core` file calls; the
//!   folders for them are created through [`fsops::ensure_dir`].

pub mod failpoints;
pub mod fsops;
pub mod git_config;
pub mod git_gate;
pub mod logs;
pub mod order;
mod orphan_list;
pub mod paths;
pub mod personal;
pub mod put_back;
pub mod staging;
pub mod suite_toml;
pub mod trash;
pub mod trust_names;
pub mod versions;
pub mod write;
mod writer;

pub use failpoints::{ENV_FAILPOINTS, FailAction, FailPoints, armed};
pub use fsops::ensure_dir;
pub use git_gate::{GIT_WAIT, GitGate};
pub use logs::{LogKind, append_local_line, append_loose_usage};
pub use order::asset_manifests;
pub use order::{CommitOp, CommitReport, ManifestEdit, OrphanWalk, OutputMove, TextEdit};
pub use paths::{
    DOCTOR_EXEMPT_PATH, Writer, WsPath, from_file, instruction_component, instruction_ok,
    is_instruction_name, name_key, names_instruction, path_data, path_key, writable,
};
pub use personal::{Personal, list_files};
pub use put_back::{Moved, PutBack};
pub use staging::{STAGING_DIR, StagingHandle};
pub use suite_toml::{
    Registered, record_workspace_id, register_workspace, register_workspace_moving, registered_id,
    remove_backup_destination, set_backup_destination, set_caps, set_desktop,
    set_workspace_file_id,
};
pub use trash::{
    ASSET_TRASH_REASON, MaintenanceReport, ORPHAN_TRASH_REASON, PurgedAsset, REJECTED_KEEP_DAYS,
    RestoreRewrite, TRASH_DIR, TRASH_KEEP_DAYS, TrashRecord, in_version_folder, parse_rfc3339,
    staging_entry,
};
pub use trust_names::NamedTrustRefs;
pub use versions::{SNAPSHOT, SealRequest, Sealed, VersionDir};
pub use write::{
    Access, ChangeKind, ChangeSink, Expect, Pending, Phase, RecoveryReport, RowsFuture, Step,
    Store, StoreError, StoreEvent, StoreRows, WriteDecision, Written, decide_write,
    lfs_pointer_oid, next_step,
};
