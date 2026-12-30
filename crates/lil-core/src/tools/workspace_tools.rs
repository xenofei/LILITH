//! The workspace tools (ARCH-003, ARCH-090, ARCH-094, ARCH-098, CORE-007; owner decisions 1
//! and 2), module `workspace`: `workspace.create`, `workspace.set_default` and
//! `workspaces.list`. `lil workspace init|use` are thin wrappers over them, and so is the Home
//! panel later; the core stays the only writer of `suite.toml` ([`register_workspace_moving`]).
//!
//! | Tool | Effect | Arguments | `structured` result |
//! |---|---|---|---|
//! | `workspace.create` | write | `{path, name?, default?}` | `{id, path, created, default, warnings}` |
//! | `workspace.set_default` | write | `{path}` | `{id, path, warnings}` |
//! | `workspaces.list` | read | `{cursor?}` | `{workspaces: [{id, path, name?, default, served, missing}], next_cursor?}` |
//!
//! **`workspaces.list`** (the top bar's switcher, APP-006; Appendix G "Session and listing
//! tools") reads `suite.toml` and writes nothing: `default_workspace` first, then each
//! `[[workspaces]]` entry, each folder once (compared with `folder_key`). An existing folder
//! has its workspace id (`Env::workspace_id`, QA-038) and canonical path, and `name` from its
//! workspace file when the file has one; a folder that is gone is `missing`, with the path as
//! registered and the id recorded in its entry, else the hash of that path made absolute
//! ([`registered_id`]). `served` marks the workspace this core serves, the default
//! (owner decision 2), when its folder exists. It pages by offset ([`super::paging`]: a page
//! ends before its rows' JSON passes `LIST_ROWS_BYTES`, ARCH-025).
//!
//! **From an agent** (a caller that isn't `ui:*` or `cli`), both tools first judge the path on
//! its text, before anything looks it up (`lil_platform::paths::may_hand_on`, no folder given):
//! a network path, a mapped drive, a device name, a `\\?\` spelling or a stray `:` is
//! `store.path_invalid`, since only you register a workspace on a share.
//!
//! **`workspace.create`:**
//! 1. The path is made absolute and passed through `check_workspace` before anything is
//!    created (QA-040), then created (`fsops::ensure_dir`), canonicalised and checked again (a
//!    junction or a short name can lead elsewhere). A refusal at the second check (or a failure
//!    between the two) removes every folder this call made, deepest first, while it is empty
//!    (`discard_new_folders`); the fail point `workspace.after_create` marks the window.
//! 2. `workspace.path_invalid`: a folder with a component Claude Code loads as instructions
//!    or settings (`.claude`, `CLAUDE*.md`, `AGENTS.md`, `.mcp.json`; CORE-040), each
//!    component compared as Win32 opens it (cut at `:`, without trailing dots and spaces), as
//!    given (before anything is made) and in its long form, for every caller
//!    (`data.reason: "instruction_surface"`, `data.path`, `data.component`); a file, the
//!    install folder or a folder inside it (ARCH-094, [`refuse_inside`]), or a folder inside
//!    another registered workspace.
//! 3. A folder that holds a workspace file (`names::workspace_file_in`: `lilith.yaml`, or the
//!    legacy one, R4) is registered only (`created: false`); the only write in it is the
//!    workspace id ([`adopt`], QA-038): a `lilith.yaml` without `id` gets its id as a targeted
//!    edit, and a copy of a registered workspace (ruling R5: its id is that of a registered
//!    folder that still exists elsewhere and still carries it) gets its own id, the hash of its
//!    path, with a warning. A legacy workspace file is never written.
//! 4. Otherwise the hub opens it and its store writes `projects/gallery/project.yaml` (the
//!    default project, a gallery project named "Gallery"), `projects/gallery/progress.md`
//!    (ARCH-098, CORE-182), the five `.gitignore` entries and the
//!    `.gitattributes` entry `projects/** -text` (CORE-040), each appended to a file that
//!    exists, then the LFS baseline block ([`LFS_BASELINE_V1`], ARCH-086), appended as the
//!    caller's write when `.gitattributes` has neither of its marker lines (with only one, or
//!    the two out of order, the file is left as it is, with a warning to repair the block by
//!    hand: [`BROKEN_BLOCK_WARNING`]), and **last**
//!    `lilith.yaml`, whose presence makes the folder a workspace. When the caller is you (a
//!    verified `ui:*` session, [`Writer::Owner`]) and the folder holds `.git`, the pre-commit
//!    size guard ([`PRE_COMMIT_V1`]) is then written create-new through
//!    `fsops::write_git_hook_new` (never the store, which refuses `.git` paths), only when
//!    `.git\hooks\pre-commit` doesn't exist and `core.hooksPath` is unset (P4b-R31), and never
//!    when `.git` is a file (a linked worktree, whose hooks live in the main repository: no hook
//!    and no warning); when that can't be checked or written, the call succeeds with a warning
//!    that says to run `lil doctor`. Any other caller's create (an agent, a script, `lil`)
//!    writes no hook, since installing an executable needs your yes (P4b-R31, plan 4b audit):
//!    `lil doctor` then reports `git.pre_commit` and offers it.
//! 5. It is registered (the default when `default` says so, or when none is set), its id
//!    recorded in its `[[workspaces]]` entry, the hub re-reads the default, and a workspace
//!    that isn't the default is closed again. When the folder isn't registered yet and a
//!    registered workspace whose folder is gone has its id, that registration moves to it
//!    (ruling R4, `register_workspace_moving`): one entry, a moved default stays the default,
//!    and the hub lets go of what it had open under the id.
//!
//! Warnings, never errors (Review Focus 4): a network or cloud-synced folder, and a volume
//! that can't track files by ID (FAT, exFAT, or volume facts that can't be read). Such a
//! workspace is created and served as one without stable IDs. The same check
//! ([`volume_warnings`]) runs at `workspace.set_default`, which returns its warnings, and at
//! every open of a workspace (`WorkspaceHub::open`), which publishes them, with the workspace's id
//! and path, as a `volume_warning` event. A restored workspace whose new local data folder
//! couldn't be filled gives a warning too, from a `workspace.create` that doesn't open it; a
//! call that would open it is refused instead (Appendix L "Bringing work back").
//!
//! **`workspace.set_default`:** the folder must hold a workspace file (`lilith.yaml`, or the
//! legacy one), and is refused like `workspace.create`'s under an instruction-named component
//! (as given and in its long form). Its `warnings` are the volume check's, as for
//! `workspace.create`. The workspace id is written and a copy re-keyed as in
//! `workspace.create`'s step 3, and a move is recognised as in its step 5. It is registered as
//! the default, the hub re-reads the default,
//! `{kind: "default_changed", id, path}` goes out on the `workspace` topic, and every other
//! workspace still open is let go of, the old default also when its folder is gone: it closes
//! once no call holds it.

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use lil_platform::fs::Probe;
use lil_platform::names::{WORKSPACE_FILE, workspace_file_in};
use lil_platform::paths::{folder_key, strip_verbatim};
use lil_platform::{Env, check_workspace};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Listed, codes};
use lil_schema::SuiteToml;
use lil_schema::workspace_yaml::{
    PROGRESS_TEMPLATE, new_project_yaml, new_workspace_yaml, read_workspace_yaml,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::paging::{offset_of, offset_page};
use super::registry::{CallCtx, Registry, typed_tool};
use crate::events::{CORE_PROCESS, PlaceComponent};
use crate::store::git_config::{GIT_RUN_LIMIT, GitFailure};
use crate::store::{
    Store, StoreError, Writer, WsPath, fsops, instruction_component, register_workspace_moving,
    registered_id, set_workspace_file_id,
};
use crate::workspace::{Access, WorkspaceHub, WorkspaceRef, volume_warnings};

/// The LILITH module of every product tool: always available, never filtered (CORE-058).
pub const WORKSPACE_MODULE: &str = "workspace";

/// The `.gitignore` entries `workspace.create` writes (CORE-040, ARCH-096).
pub const GITIGNORE_ENTRIES: [&str; 5] = [
    ".lilith/",
    ".trash/",
    "inbox/*",
    "projects/*/assets/*/candidates/",
    "projects/*/assets/*/work/",
];

/// The `.gitattributes` entry `workspace.create` writes (CORE-040 clarification).
pub const GITATTRIBUTES_ENTRY: &str = "projects/** -text";

/// The first line of the LFS baseline block (ARCH-086; Appendix H "LFS baseline and size
/// guard").
pub const LFS_BEGIN: &str = "# >>> LILITH LFS baseline v1";
/// The last line of the LFS baseline block.
pub const LFS_END: &str = "# <<< LILITH LFS baseline v1";

/// The binary classes of the LFS baseline, in the block's order: the extensions of a class
/// (a row each, in lower and upper case), or none for a folder class, whose row is
/// `projects/**/<name>/**` (document chunks and thumbnails).
pub const LFS_CLASSES: [(&str, &[&str]); 8] = [
    (
        "raster",
        &[
            "png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff", "psd", "exr", "hdr", "tga",
            "dds", "ktx2", "avif",
        ],
    ),
    ("chunks", &[]),
    ("thumbs", &[]),
    (
        "3D",
        &["glb", "fbx", "obj", "blend", "usd", "usdc", "usdz", "abc"],
    ),
    (
        "audio",
        &["wav", "flac", "ogg", "mp3", "m4a", "aif", "aiff"],
    ),
    ("video", &["mp4", "mov", "webm", "mkv", "avi"]),
    ("fonts", &["ttf", "otf", "woff", "woff2"]),
    ("archives", &["zip", "7z", "rar", "tar", "gz"]),
];

/// The block `workspace.create` and `lil doctor` (after `y`) append to `.gitattributes`, as
/// Appendix H gives it: every row active (OD-13), LF line endings (an append uses the file's).
pub const LFS_BASELINE_V1: &str = r##"# >>> LILITH LFS baseline v1
projects/**/*.png filter=lfs diff=lfs merge=lfs -text
projects/**/*.PNG filter=lfs diff=lfs merge=lfs -text
projects/**/*.jpg filter=lfs diff=lfs merge=lfs -text
projects/**/*.JPG filter=lfs diff=lfs merge=lfs -text
projects/**/*.jpeg filter=lfs diff=lfs merge=lfs -text
projects/**/*.JPEG filter=lfs diff=lfs merge=lfs -text
projects/**/*.webp filter=lfs diff=lfs merge=lfs -text
projects/**/*.WEBP filter=lfs diff=lfs merge=lfs -text
projects/**/*.gif filter=lfs diff=lfs merge=lfs -text
projects/**/*.GIF filter=lfs diff=lfs merge=lfs -text
projects/**/*.bmp filter=lfs diff=lfs merge=lfs -text
projects/**/*.BMP filter=lfs diff=lfs merge=lfs -text
projects/**/*.tif filter=lfs diff=lfs merge=lfs -text
projects/**/*.TIF filter=lfs diff=lfs merge=lfs -text
projects/**/*.tiff filter=lfs diff=lfs merge=lfs -text
projects/**/*.TIFF filter=lfs diff=lfs merge=lfs -text
projects/**/*.psd filter=lfs diff=lfs merge=lfs -text
projects/**/*.PSD filter=lfs diff=lfs merge=lfs -text
projects/**/*.exr filter=lfs diff=lfs merge=lfs -text
projects/**/*.EXR filter=lfs diff=lfs merge=lfs -text
projects/**/*.hdr filter=lfs diff=lfs merge=lfs -text
projects/**/*.HDR filter=lfs diff=lfs merge=lfs -text
projects/**/*.tga filter=lfs diff=lfs merge=lfs -text
projects/**/*.TGA filter=lfs diff=lfs merge=lfs -text
projects/**/*.dds filter=lfs diff=lfs merge=lfs -text
projects/**/*.DDS filter=lfs diff=lfs merge=lfs -text
projects/**/*.ktx2 filter=lfs diff=lfs merge=lfs -text
projects/**/*.KTX2 filter=lfs diff=lfs merge=lfs -text
projects/**/*.avif filter=lfs diff=lfs merge=lfs -text
projects/**/*.AVIF filter=lfs diff=lfs merge=lfs -text
projects/**/chunks/** filter=lfs diff=lfs merge=lfs -text
projects/**/thumbs/** filter=lfs diff=lfs merge=lfs -text
projects/**/*.glb filter=lfs diff=lfs merge=lfs -text
projects/**/*.GLB filter=lfs diff=lfs merge=lfs -text
projects/**/*.fbx filter=lfs diff=lfs merge=lfs -text
projects/**/*.FBX filter=lfs diff=lfs merge=lfs -text
projects/**/*.obj filter=lfs diff=lfs merge=lfs -text
projects/**/*.OBJ filter=lfs diff=lfs merge=lfs -text
projects/**/*.blend filter=lfs diff=lfs merge=lfs -text
projects/**/*.BLEND filter=lfs diff=lfs merge=lfs -text
projects/**/*.usd filter=lfs diff=lfs merge=lfs -text
projects/**/*.USD filter=lfs diff=lfs merge=lfs -text
projects/**/*.usdc filter=lfs diff=lfs merge=lfs -text
projects/**/*.USDC filter=lfs diff=lfs merge=lfs -text
projects/**/*.usdz filter=lfs diff=lfs merge=lfs -text
projects/**/*.USDZ filter=lfs diff=lfs merge=lfs -text
projects/**/*.abc filter=lfs diff=lfs merge=lfs -text
projects/**/*.ABC filter=lfs diff=lfs merge=lfs -text
projects/**/*.wav filter=lfs diff=lfs merge=lfs -text
projects/**/*.WAV filter=lfs diff=lfs merge=lfs -text
projects/**/*.flac filter=lfs diff=lfs merge=lfs -text
projects/**/*.FLAC filter=lfs diff=lfs merge=lfs -text
projects/**/*.ogg filter=lfs diff=lfs merge=lfs -text
projects/**/*.OGG filter=lfs diff=lfs merge=lfs -text
projects/**/*.mp3 filter=lfs diff=lfs merge=lfs -text
projects/**/*.MP3 filter=lfs diff=lfs merge=lfs -text
projects/**/*.m4a filter=lfs diff=lfs merge=lfs -text
projects/**/*.M4A filter=lfs diff=lfs merge=lfs -text
projects/**/*.aif filter=lfs diff=lfs merge=lfs -text
projects/**/*.AIF filter=lfs diff=lfs merge=lfs -text
projects/**/*.aiff filter=lfs diff=lfs merge=lfs -text
projects/**/*.AIFF filter=lfs diff=lfs merge=lfs -text
projects/**/*.mp4 filter=lfs diff=lfs merge=lfs -text
projects/**/*.MP4 filter=lfs diff=lfs merge=lfs -text
projects/**/*.mov filter=lfs diff=lfs merge=lfs -text
projects/**/*.MOV filter=lfs diff=lfs merge=lfs -text
projects/**/*.webm filter=lfs diff=lfs merge=lfs -text
projects/**/*.WEBM filter=lfs diff=lfs merge=lfs -text
projects/**/*.mkv filter=lfs diff=lfs merge=lfs -text
projects/**/*.MKV filter=lfs diff=lfs merge=lfs -text
projects/**/*.avi filter=lfs diff=lfs merge=lfs -text
projects/**/*.AVI filter=lfs diff=lfs merge=lfs -text
projects/**/*.ttf filter=lfs diff=lfs merge=lfs -text
projects/**/*.TTF filter=lfs diff=lfs merge=lfs -text
projects/**/*.otf filter=lfs diff=lfs merge=lfs -text
projects/**/*.OTF filter=lfs diff=lfs merge=lfs -text
projects/**/*.woff filter=lfs diff=lfs merge=lfs -text
projects/**/*.WOFF filter=lfs diff=lfs merge=lfs -text
projects/**/*.woff2 filter=lfs diff=lfs merge=lfs -text
projects/**/*.WOFF2 filter=lfs diff=lfs merge=lfs -text
projects/**/*.zip filter=lfs diff=lfs merge=lfs -text
projects/**/*.ZIP filter=lfs diff=lfs merge=lfs -text
projects/**/*.7z filter=lfs diff=lfs merge=lfs -text
projects/**/*.7Z filter=lfs diff=lfs merge=lfs -text
projects/**/*.rar filter=lfs diff=lfs merge=lfs -text
projects/**/*.RAR filter=lfs diff=lfs merge=lfs -text
projects/**/*.tar filter=lfs diff=lfs merge=lfs -text
projects/**/*.TAR filter=lfs diff=lfs merge=lfs -text
projects/**/*.gz filter=lfs diff=lfs merge=lfs -text
projects/**/*.GZ filter=lfs diff=lfs merge=lfs -text
# <<< LILITH LFS baseline v1
"##;

/// LILITH's pre-commit hook, as Appendix H describes it (OD-14: 50 MiB by default): a POSIX
/// `sh` script whose line 1 is `#!/bin/sh` (Git for Windows runs an extensionless hook only
/// when it starts with `#!`) and whose line 2 is the marker [`PRE_COMMIT_MARKER`]. It judges
/// the staged object's size, never the attributes, with one git process for all the staged
/// paths (plan 4b audit, 2026-11-29): `git diff --cached --raw -z` lists each added,
/// modified or type-changed entry's mode, object and path; GNU `sed -z` turns them into
/// `<object> <mode> <path>` records, leaving out submodules (gitlinks, mode `160000`, which have no blob here);
/// one `git cat-file -Z --batch-check` sizes them all; and one `sh` per `xargs -0 -r` batch
/// judges the sizes, so a commit that only deletes judges nothing. Each step writes a file in
/// the `.git` folder first, so any failing step stops the commit (POSIX `sh` has no
/// `pipefail`). Replace refs are ignored (`GIT_NO_REPLACE_OBJECTS`), so the size is the stored
/// object's.
pub const PRE_COMMIT_V1: &str = r##"#!/bin/sh
# lilith-pre-commit v1
# LILITH's pre-commit size guard (ARCH-086). It refuses a commit that stages a file whose blob
# is larger than lilith.maxPlainBlobMiB (default 50, clamped to 1-100). A blob that large can't
# be a Git LFS pointer, so the file isn't in LFS, whatever .gitattributes says. It judges the
# staged object only. git commit --no-verify skips it.
limit=$(git config --get lilith.maxPlainBlobMiB)
sign=
case "$limit" in
  -*) sign=-; limit=${limit#-} ;;
  +*) limit=${limit#+} ;;
esac
case "$limit" in
  ''|*[!0-9]*) sign=; limit=50 ;;
esac
# Without its leading zeros, a long value is clamped by its length, never by arithmetic.
limit=${limit#"${limit%%[!0]*}"}
if [ -n "$sign" ] || [ -z "$limit" ]; then
  limit=1
elif [ ${#limit} -gt 3 ] || [ "$limit" -gt 100 ]; then
  limit=100
fi
LILITH_LIMIT_BYTES=$((limit * 1048576))
export LILITH_LIMIT_BYTES
# The object actually stored is judged: a replace ref doesn't change its size.
GIT_NO_REPLACE_OBJECTS=1
export GIT_NO_REPLACE_OBJECTS
stop() {
  echo "LILITH: the size guard $1, so this commit is stopped. git commit --no-verify skips the check." >&2
  exit 1
}
gitdir=$(git rev-parse --absolute-git-dir) || stop "couldn't find the repository's .git folder"
raw="$gitdir/lilith-pre-commit.$$.raw.tmp"
staged="$gitdir/lilith-pre-commit.$$.staged.tmp"
sizes="$gitdir/lilith-pre-commit.$$.sizes.tmp"
trap 'rm -f "$raw" "$staged" "$sizes"' EXIT
# Each staged added, modified or type-changed entry (a renamed file counts as added, a link
# replaced by a file as type-changed) with its mode, object and path, NUL-separated. Every step
# writes a file first, so a failing one stops the commit (sh has no pipefail).
git diff --cached --raw -z --no-abbrev --no-renames --diff-filter=AMT >"$raw" ||
  stop "couldn't list the staged files (git diff --cached failed)"
# One "<object> <mode> <path>" record per entry. A submodule (a gitlink, mode 160000) stages a
# commit of another repository, not a blob, so it is left out.
sed -z 'N;s/^:[0-7]* \([0-7]*\) [0-9a-f]* \([0-9a-f]*\) [AMT]\x00/\2 \1 /;/^[0-9a-f]* 160000 /d' "$raw" >"$staged" ||
  stop "couldn't read the staged list (sed failed)"
# One git process sizes them all: "<size> <mode> <path>", or "<object> missing".
git cat-file -Z --batch-check='%(objectsize) %(rest)' <"$staged" >"$sizes" ||
  stop "couldn't size the staged files (git cat-file failed)"
refused=$(xargs -0 -r sh -c '
  for r do
    size=${r%% *}
    rest=${r#* }
    mode=${rest%% *}
    path=${rest#* }
    case "$size$mode" in
      ""|*[!0-9]*) printf "?%s\n" "$size"; continue ;;
    esac
    if [ "$size" -gt "$LILITH_LIMIT_BYTES" ]; then
      name=${path##*/}
      case "$name" in
        *.*) track="*.${name##*.}" ;;
        *) track=$path ;;
      esac
      printf "  %s (%s MiB): git lfs install, then git lfs track \"%s\", then git add .gitattributes \"%s\"\n" \
        "$path" "$(( (size + 1048575) / 1048576 ))" "$track" "$path"
    fi
  done
  ' _ <"$sizes") || stop "couldn't check the staged files (xargs exited $?)"
# An object git couldn't size is named by its path, and refused.
missing=$(printf '%s\n' "$refused" | sed -n 's/^?//p')
if [ -n "$missing" ]; then
  refused=$(printf '%s\n' "$refused" | sed '/^?/d')
  LILITH_MISSING=" $(printf '%s ' $missing)"
  export LILITH_MISSING
  unread=$(xargs -0 -r sh -c '
    for r do
      case "$LILITH_MISSING" in
        *" ${r%% *} "*) rest=${r#* }; printf "  %s (its staged size could not be read)\n" "${rest#* }" ;;
      esac
    done
    ' _ <"$staged") || stop "couldn't check the staged files (xargs exited $?)"
  [ -n "$unread" ] || unread=$(printf '  %s (its staged size could not be read)\n' $missing)
  refused="$refused${refused:+
}$unread"
fi
if [ -n "$refused" ]; then
  {
    echo "LILITH: this commit is refused. These staged files are larger than $limit MiB and are not in Git LFS:"
    printf '%s\n' "$refused"
    echo "Track each one with Git LFS as shown (git lfs install is needed once in each clone), or set another limit with git config lilith.maxPlainBlobMiB <1-100>."
    echo "git commit --no-verify skips this check."
  } >&2
  exit 1
fi
exit 0
"##;

/// Line 2 of [`PRE_COMMIT_V1`], by which `lil doctor` recognises the suite's hook (PF-31).
pub const PRE_COMMIT_MARKER: &str = "# lilith-pre-commit v1";

/// The first project of every new workspace, its default project (ARCH-098, CORE-182).
const GALLERY: &str = crate::projects::DEFAULT_PROJECT;

// The volume check's warnings live with the check, in the workspace module, which every open
// runs; the tools name them from there.
pub use crate::workspace::{NETWORK_WARNING, NO_FILE_IDS_WARNING};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceCreateArgs {
    /// The workspace folder, as an absolute path. It is created when it doesn't exist.
    pub path: String,
    /// The name written to `lilith.yaml`; the folder's name when omitted.
    #[serde(default)]
    pub name: Option<String>,
    /// Make it the default workspace. Omitted, it becomes the default when none is set.
    #[serde(default)]
    pub default: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceCreateResult {
    /// The workspace id: 16 hex characters.
    pub id: String,
    /// The canonical folder.
    pub path: String,
    /// `false` when the folder already held a workspace file and was only registered.
    pub created: bool,
    /// Whether it is the default workspace now.
    pub default: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetDefaultArgs {
    /// A workspace folder (it holds `lilith.yaml`, or the legacy workspace file), as an
    /// absolute path.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetDefaultResult {
    pub id: String,
    pub path: String,
    /// The volume check's warnings (Review Focus 4), as for `workspace.create`.
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListArgs {
    /// The previous page's `next_cursor`.
    pub cursor: Option<String>,
}

/// One workspace of `workspaces.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkspaceListed {
    /// 16 hex characters.
    pub id: String,
    pub path: String,
    /// The workspace file's `name`, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub default: bool,
    /// The workspace this core serves.
    pub served: bool,
    /// Its folder is gone.
    pub missing: bool,
    /// Why a registered path that is there isn't a usable folder: `not_a_folder` (a file is
    /// there) or `unreadable` (it can't be resolved); absent when it is a folder or gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<WorkspaceProblem>,
}

/// Why a registered workspace path isn't a usable folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceProblem {
    NotAFolder,
    Unreadable,
}

/// What a workspace too large to list keeps (`lil_protocol::RowStub`, ARCH-025): its id, and
/// whether it is the default, so the default is still known.
const LISTED_IDS: &[&str] = &["id", "default"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListResult {
    pub workspaces: Vec<Listed<WorkspaceListed>>,
    /// Pass it as `cursor` for the next page; absent on the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

const LIST_DESCRIPTION: &str = "The registered workspaces: the default first, each with its \
    id, folder, name, whether it is the default, whether this core serves it (only the default \
    is served) and whether its folder is missing. workspace.set_default changes the default. \
    A row over 64 KiB of JSON is listed as its id and default with row_cut: true. A page may \
    end before the \
    list does (under 3 MiB): pass its next_cursor as cursor for the rest.";

/// What the workspace tools share.
struct Tools {
    hub: Arc<WorkspaceHub>,
    env: Env,
    probe: Arc<dyn Probe>,
    /// Added to every `git` `workspace.create` runs (`CoreConfig.git_env`).
    git_env: Arc<Vec<(OsString, OsString)>>,
    /// One change of the default at a time: held from the read of the old default until its
    /// change is told and the other workspaces are let go of ([`default_switched`]), so two
    /// switches at once tell theirs in the order `suite.toml` took them, and neither closes what
    /// the other just made the default. Nothing under it takes it again, and a close under it
    /// waits for no call, so only another switch waits for it.
    switching: tokio::sync::Mutex<()>,
}

const CREATE_DESCRIPTION: &str = "Create a LILITH workspace in a folder, or register a \
    folder that already is one, in suite.toml. A new workspace gets lilith.yaml, the \
    Gallery project (its default project), .gitignore and .gitattributes entries. It becomes the default \
    workspace when `default` is true, or when no default is set; the core serves only the \
    default workspace. Warnings name volumes where files can't be tracked by ID.";

const SET_DEFAULT_DESCRIPTION: &str = "Make a workspace folder (one that holds \
    lilith.yaml) the default workspace, the one the core serves. It is registered in \
    suite.toml if it isn't yet. Sessions in the old default get workspace.unsupported.";

/// Registers `workspace.create` and `workspace.set_default` (module `workspace`). `git_env`
/// is added to every `git` `workspace.create` runs.
pub fn register_workspace_tools(
    reg: &mut Registry,
    hub: Arc<WorkspaceHub>,
    env: Env,
    probe: Arc<dyn Probe>,
    git_env: Arc<Vec<(OsString, OsString)>>,
) {
    let tools = Arc::new(Tools {
        hub,
        env,
        probe,
        git_env,
        switching: tokio::sync::Mutex::new(()),
    });
    let t = tools.clone();
    reg.register(typed_tool(
        "workspace.create",
        CREATE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: WorkspaceCreateArgs| {
            let t = t.clone();
            Box::pin(async move { create(&t, ctx, args).await })
        },
    ));
    let t = tools.clone();
    reg.register(typed_tool(
        "workspace.set_default",
        SET_DEFAULT_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: SetDefaultArgs| {
            let t = t.clone();
            Box::pin(async move { set_default(&t, ctx, args).await })
        },
    ));
    let t = tools;
    reg.register(typed_tool(
        "workspaces.list",
        LIST_DESCRIPTION,
        EffectClass::Read,
        WORKSPACE_MODULE,
        move |ctx, args: ListArgs| {
            let t = t.clone();
            let ctx_trace = ctx.trace_id.clone();
            Box::pin(async move {
                let skip = offset_of(args.cursor.as_deref(), "workspaces.list", &ctx_trace)?;
                t.hub.refresh_default();
                let served = t.hub.default_id();
                let env = t.env.clone();
                let workspaces =
                    tokio::task::spawn_blocking(move || listed(&env, served.as_deref()))
                        .await
                        .map_err(|e| {
                            ErrorBody::new(
                                &codes::CORE_BUG,
                                format!(
                                    "Listing the workspaces failed: {e}. This is a bug in LILITH."
                                ),
                                &ctx_trace,
                            )
                        })?
                        .map_err(|why| ErrorBody::new(&codes::STORE_IO, why, &ctx_trace))?;
                let (workspaces, next_cursor) = offset_page(workspaces, skip, LISTED_IDS);
                let summary = format!("{} workspace(s)", workspaces.len());
                Ok((
                    ListResult {
                        workspaces,
                        next_cursor,
                    },
                    summary,
                ))
            })
        },
    ));
}

/// `workspaces.list`'s entries (module docs); `served` is the id of the workspace this core
/// serves. No `suite.toml` registers none; one that can't be read or isn't valid is the
/// message of a `store.io` error, as the workspace tools that write it give (review M4).
fn listed(env: &Env, served: Option<&str>) -> Result<Vec<WorkspaceListed>, String> {
    let file = env.suite_toml_to_read();
    let text = match env.read_suite_toml() {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(format!(
                "The workspace registry can't be read ({e}): {}",
                file.display()
            ));
        }
    };
    let suite = SuiteToml::parse(&text).map_err(|e| {
        format!(
            "The workspace registry is not valid ({e}); fix or remove it, or run lil doctor: {}",
            file.display()
        )
    })?;
    let default = suite
        .default_workspace
        .clone()
        .filter(|p| !p.is_empty())
        .map(|p| folder_key(Path::new(&p)));
    let paths = suite
        .default_workspace
        .iter()
        .chain(suite.workspaces.iter().map(|w| &w.path))
        .filter(|p| !p.is_empty());
    let recorded = |key: &str| {
        suite
            .workspaces
            .iter()
            .find(|w| folder_key(Path::new(&w.path)) == key)
            .and_then(|w| w.id())
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for registered in paths {
        let key = folder_key(Path::new(registered));
        if !seen.insert(key.clone()) {
            continue;
        }
        let is_default = default.as_deref() == Some(key.as_str());
        let entry = match std::fs::canonicalize(registered) {
            // A file at the registered path is the wrong type, not missing (review M5).
            Ok(canonical) if !canonical.is_dir() => {
                let path = strip_verbatim(&canonical);
                check_workspace(&path);
                WorkspaceListed {
                    id: Env::workspace_id(&canonical),
                    path: path.display().to_string(),
                    name: None,
                    default: is_default,
                    served: false,
                    missing: false,
                    problem: Some(WorkspaceProblem::NotAFolder),
                }
            }
            Ok(canonical) => {
                let path = strip_verbatim(&canonical);
                check_workspace(&path);
                let id = Env::workspace_id(&canonical);
                let name = workspace_file_in(&path)
                    .and_then(|file| std::fs::read_to_string(file).ok())
                    .and_then(|text| read_workspace_yaml(&text).ok())
                    .and_then(|ws| ws.name);
                WorkspaceListed {
                    served: served == Some(id.as_str()),
                    id,
                    path: path.display().to_string(),
                    name,
                    default: is_default,
                    missing: false,
                    problem: None,
                }
            }
            Err(e) => {
                let gone = e.kind() == std::io::ErrorKind::NotFound;
                WorkspaceListed {
                    id: registered_id(registered, recorded(&key)),
                    path: registered.clone(),
                    name: None,
                    default: is_default,
                    served: false,
                    missing: gone,
                    problem: (!gone).then_some(WorkspaceProblem::Unreadable),
                }
            }
        };
        out.push(entry);
    }
    Ok(out)
}

/// ARCH-094: `Err` (why) when `path` is the install folder or inside it, folders compared with
/// `folder_key`; `Ok` without an install folder (dev and test channels).
///
/// # Errors
/// Why the folder is refused.
pub fn refuse_inside(path: &Path, install_dir: Option<&Path>) -> Result<(), String> {
    let Some(install) = install_dir else {
        return Ok(());
    };
    if is_inside(&folder_key(path), &folder_key(install)) {
        return Err(format!(
            "it is the LILITH install folder \"{}\" or inside it, which updates replace",
            install.display()
        ));
    }
    Ok(())
}

/// Whether the folder key `key` is `base` or below it.
fn is_inside(key: &str, base: &str) -> bool {
    if key == base {
        return true;
    }
    let prefix = if base.ends_with('\\') {
        base.to_string()
    } else {
        format!("{base}\\")
    };
    key.starts_with(&prefix)
}

/// `workspace.path_invalid` for `path`.
fn path_invalid(path: &str, why: &str, trace_id: &str) -> ErrorBody {
    let mut error = ErrorBody::new(
        &codes::WORKSPACE_PATH_INVALID,
        format!("\"{path}\" can't be used as a workspace: {why}."),
        trace_id,
    );
    error.data = Some(json!({ "path": path, "why": why }));
    error
}

/// `workspace.path_invalid` (`data.reason: "instruction_surface"`) for a folder `path` (as
/// given) whose form `checked` has a component Claude Code loads as instructions or settings:
/// everything the suite writes in the workspace would land under it (CORE-040). `None` for
/// any other folder. Refused for every caller, the app's included.
fn instruction_refusal(path: &str, checked: &Path, trace_id: &str) -> Option<ErrorBody> {
    let component = instruction_component(checked)?;
    let mut error = path_invalid(
        path,
        &format!(
            "its folder \"{component}\" is one Claude Code loads as instructions or settings, \
             so nothing the suite writes may go there"
        ),
        trace_id,
    );
    if let Some(serde_json::Value::Object(data)) = error.data.as_mut() {
        data.insert("reason".into(), json!("instruction_surface"));
        data.insert("component".into(), json!(component));
    }
    Some(error)
}

/// `path` made absolute (relative paths are taken from the core's folder).
fn absolute(path: &str, trace_id: &str) -> Result<PathBuf, ErrorBody> {
    if path.trim().is_empty() {
        return Err(path_invalid(path, "the path is empty", trace_id));
    }
    std::path::absolute(path).map_err(|e| path_invalid(path, &e.to_string(), trace_id))
}

/// The workspace at the existing folder `abs`: its id and canonical path (without `\\?\`),
/// after the harness guard has seen the canonical path too.
fn resolve(abs: &Path, shown: &str, trace_id: &str) -> Result<WorkspaceRef, ErrorBody> {
    let canonical = std::fs::canonicalize(abs).map_err(|e| {
        path_invalid(
            shown,
            &format!("the folder can't be opened ({e})"),
            trace_id,
        )
    })?;
    let path = strip_verbatim(&canonical);
    check_workspace(&path);
    Ok(WorkspaceRef {
        id: Env::workspace_id(&canonical),
        path,
    })
}

/// Step 3's one write in a workspace that is registered, not created (QA-038; rulings R3 and
/// R5), before it is registered: a copy of a registered workspace ([`copy_of`]) gets its own
/// id, the hash of its path, and the warning that says so; otherwise a `lilith.yaml` without
/// `id` gets `ws.id` (its path's hash). Returns the workspace with the id it now has. A
/// `lilith.yaml` whose id can't be added is logged and registered as it is (the first
/// read-write open adds it); a copy whose id can't be changed is refused, since two folders
/// would claim one id.
///
/// # Errors
/// The store's error for a copy's `lilith.yaml` that can't be written.
async fn adopt(
    t: &Tools,
    ws: WorkspaceRef,
    trace_id: &str,
) -> Result<(WorkspaceRef, Option<String>), ErrorBody> {
    let fp = t.hub.failpoints();
    let (root, id, env) = (ws.path.clone(), ws.id.clone(), t.env.clone());
    let original = tokio::task::spawn_blocking(move || copy_of(&env, &root, &id))
        .await
        .unwrap_or_default();
    if let Some(original) = original {
        let own = Env::workspace_hash(&ws.path);
        set_workspace_file_id(&ws.path, &own, false, fp)
            .await
            .map_err(|e| e.to_error(trace_id))?;
        tracing::warn!(workspace = %ws.path.display(), original = %original.display(), id = %own, "a copy of a registered workspace was given its own id");
        let warning = format!(
            "This folder is a copy of the registered workspace \"{}\" (its lilith.yaml has the \
             same id), so it was given its own id; the two are separate workspaces.",
            original.display()
        );
        return Ok((
            WorkspaceRef {
                id: own,
                path: ws.path,
            },
            Some(warning),
        ));
    }
    let written = set_workspace_file_id(&ws.path, &ws.id, true, fp).await;
    if written.is_ok() {
        t.hub
            .events()
            .diagnostics_sink()
            .at(crate::events::PlaceComponent::Workspace, &ws.id)
            .passed(
                &lil_protocol::codes::CORE_UPKEEP_FAILED,
                crate::events::Op::of("workspace.write_id"),
            );
    }
    if let Err(e) = written {
        tracing::warn!(workspace = %ws.path.display(), error = %e, "the workspace id can't be written; the first read-write open writes it");
        let diagnostics = t
            .hub
            .events()
            .diagnostics_sink()
            .at(crate::events::PlaceComponent::Workspace, &ws.id);
        diagnostics.report(
            &lil_protocol::codes::CORE_UPKEEP_FAILED, crate::events::Op::of("workspace.write_id"),
            &format!("The workspace id can't be written to lilith.yaml; the first read-write open writes it: {e}"),
            serde_json::Value::Null,
        );
    }
    Ok((ws, None))
}

/// A restored workspace (`<side folder>\workspace`, Appendix L "Bringing work back") whose local
/// data folder doesn't exist yet, as a copy beside its original or in place of it on another
/// volume: that folder is filled from the side folder's `local-data\workspace\` before its first
/// open ([`crate::backup::restore::fill_local_data`]). An existing local data folder, the
/// original's, is left as it is. A fill that fails leaves no local data folder and is logged by
/// the workspace's id only. When the call would open the workspace (`opens`), which would make
/// it a new local data folder, the call is refused (`store.disk_full` with no room, else
/// `store.io`) before anything is registered, so trying it again fills the folder; otherwise the
/// call goes on with a warning that the fill is tried again.
async fn fill_restored(
    t: &Tools,
    ws: &WorkspaceRef,
    opens: bool,
    trace_id: &str,
) -> Result<Option<String>, ErrorBody> {
    use crate::backup::restore::{FillError, fill_local_data};
    let (env, path, id) = (t.env.clone(), ws.path.clone(), ws.id.clone());
    let fp = t.hub.failpoints().clone();
    let diagnostics = t
        .hub
        .events()
        .diagnostics_sink()
        .at(PlaceComponent::Process, CORE_PROCESS);
    let filled = tokio::task::spawn_blocking(move || {
        let local = env
            .workspace_local_dir_for(&path, &id)
            .map_err(|_| FillError::Io(std::io::ErrorKind::InvalidInput))?;
        fill_local_data(
            &path,
            &id,
            &local,
            &lil_platform::volume::free_bytes,
            &fp,
            &diagnostics,
        )
    })
    .await
    .unwrap_or(Err(FillError::Io(std::io::ErrorKind::Other)));
    match filled {
        Ok(true) => {
            tracing::info!(
                id = %ws.id,
                "a restored workspace's new local data folder was filled from its side folder"
            );
            Ok(None)
        }
        Ok(false) => Ok(None),
        Err(e) => {
            tracing::warn!(answered = true,
                id = %ws.id,
                why = %e.why(),
                refused = opens,
                "a restored workspace's new local data folder couldn't be filled"
            );
            if !opens {
                return Ok(Some(e.warning()));
            }
            let code = match e {
                FillError::NoRoom { .. } => &codes::STORE_DISK_FULL,
                FillError::Io(_) => &codes::STORE_IO,
            };
            Err(ErrorBody::new(code, e.refusal(), trace_id))
        }
    }
}

/// The registered workspace folder `ws` is a copy of (ruling R5): another registered folder
/// (`default_workspace` or a `[[workspaces]]` entry, compared with `folder_key`) that still
/// exists and whose workspace id is `id`. `None` when there is none or `suite.toml` can't be
/// read.
fn copy_of(env: &Env, ws: &Path, id: &str) -> Option<PathBuf> {
    let text = env.read_suite_toml().ok()?;
    let suite = SuiteToml::parse(&text).ok()?;
    let own = folder_key(ws);
    suite
        .default_workspace
        .iter()
        .chain(suite.workspaces.iter().map(|w| &w.path))
        .filter(|p| !p.is_empty())
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .filter(|canonical| canonical.is_dir())
        .map(|canonical| (strip_verbatim(&canonical), Env::workspace_id(&canonical)))
        .find(|(path, other)| folder_key(path) != own && other == id)
        .map(|(path, _)| path)
}

/// The folders registered in `suite.toml` (none when it is missing or doesn't parse; a write
/// then reports the file itself).
fn registered(env: &Env) -> Vec<String> {
    env.read_suite_toml()
        .ok()
        .and_then(|text| SuiteToml::parse(&text).ok())
        .map(|suite| {
            suite
                .workspaces
                .into_iter()
                .map(|w| w.path)
                .filter(|p| !p.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Step 2's refusals for `path`, in this order: a file, the install folder, a folder inside
/// another registered workspace.
fn refusal(path: &Path, env: &Env) -> Option<String> {
    if path.is_file() {
        return Some("it is a file, not a folder".to_string());
    }
    if let Err(why) = refuse_inside(path, env.install_dir().as_deref()) {
        return Some(why);
    }
    let key = folder_key(path);
    registered(env)
        .into_iter()
        .find(|other| {
            let other = folder_key(Path::new(other));
            key != other && is_inside(&key, &other)
        })
        .map(|other| format!("it is inside the registered workspace \"{other}\""))
}

/// `text` with each of `lines` that it lacks appended, in the file's own line ending; the
/// text itself when it has them all.
pub(crate) fn with_lines(text: &str, lines: &[&str]) -> String {
    let have: HashSet<&str> = text.lines().map(str::trim_end).collect();
    let missing: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !have.contains(l))
        .collect();
    if missing.is_empty() {
        return text.to_string();
    }
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    for line in missing {
        out.push_str(line);
        out.push_str(eol);
    }
    out
}

/// `workspace.create`'s warning when `.gitattributes` holds a broken LFS baseline block
/// ([`LfsBlock::Broken`]), which it leaves as it is.
pub const BROKEN_BLOCK_WARNING: &str = ".gitattributes has only one of the LILITH LFS baseline \
     block's marker lines, or the two out of order, so it was left as it is. Repair the block \
     by hand (it starts with `# >>> LILITH LFS baseline v1` and ends with `# <<< LILITH LFS \
     baseline v1`), then run lil doctor.";

/// Where a `.gitattributes` text stands with the LFS baseline block ([`lfs_block`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LfsBlock {
    /// Its begin line ([`LFS_BEGIN`]) and, after it, its end line ([`LFS_END`]).
    Present,
    /// Neither marker line.
    Missing,
    /// One marker line without the other, or the end before the begin: repaired by hand.
    Broken,
}

/// Where `text` stands with the LFS baseline block. Only the marker lines count (compared
/// without trailing white space): you may edit the lines inside the block.
pub(crate) fn lfs_block(text: &str) -> LfsBlock {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    match lines.iter().position(|l| *l == LFS_BEGIN) {
        Some(begin) if lines[begin + 1..].contains(&LFS_END) => LfsBlock::Present,
        None if !lines.contains(&LFS_END) => LfsBlock::Missing,
        _ => LfsBlock::Broken,
    }
}

/// `text` with [`LFS_BASELINE_V1`] appended in the file's own line ending (LF for a new
/// file) when it has neither marker line ([`LfsBlock::Missing`]); the text itself otherwise.
pub(crate) fn with_lfs_block(text: &str) -> String {
    if lfs_block(text) != LfsBlock::Missing {
        return text.to_string();
    }
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    for line in LFS_BASELINE_V1.lines() {
        out.push_str(line);
        out.push_str(eol);
    }
    out
}

/// Where the workspace repository's pre-commit hook stands ([`hook_state`]; P4b-R31).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HookState {
    /// `core.hooksPath` is set (to this value): git runs the hooks there, never
    /// `.git\hooks`, so the suite's hook isn't installed.
    HooksPath(String),
    /// `.git` is a file: the workspace is a linked worktree, whose hooks live in the main
    /// repository's git folder, so the suite's hook isn't installed here.
    LinkedWorktree,
    /// `.git\hooks\pre-commit` is the suite's hook: its line 2 is [`PRE_COMMIT_MARKER`].
    Ours,
    /// Something else is at `.git\hooks\pre-commit`.
    Other,
    /// Neither a hook nor `core.hooksPath`: the suite's hook can be installed.
    Missing,
}

/// The pre-commit hook's state in the workspace repository, whose effective `core.hooksPath` is
/// `hooks_path` ([`Store::repo_config`]).
///
/// # Errors
/// Why the hook can't be read.
pub(crate) async fn hook_state(
    store: &Store,
    hooks_path: Option<&str>,
) -> Result<HookState, String> {
    let git_dir = store.root().join(".git");
    if let Some(path) = hooks_path {
        return Ok(HookState::HooksPath(path.to_string()));
    }
    if std::fs::symlink_metadata(&git_dir).is_ok_and(|m| m.is_file()) {
        return Ok(HookState::LinkedWorktree);
    }
    let hook = git_dir.join("hooks").join("pre-commit");
    let found = tokio::task::spawn_blocking(move || {
        let long = lil_platform::fs::long_path(&hook);
        match std::fs::symlink_metadata(&long) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            // A folder or a link that can't be read is another hook all the same.
            Ok(m) if !m.is_file() => Ok(Some(std::fs::read(&long).unwrap_or_default())),
            Ok(_) => std::fs::read(&long).map(Some),
            Err(e) => Err(e),
        }
    })
    .await
    .unwrap_or_else(|e| Err(std::io::Error::other(e)))
    .map_err(|e| format!("the hook can't be read: {e}"))?;
    Ok(match found {
        None => HookState::Missing,
        Some(bytes) if second_line(&bytes) == Some(PRE_COMMIT_MARKER.as_bytes()) => HookState::Ours,
        Some(_) => HookState::Other,
    })
}

/// Line 2 of `bytes`, without its line ending.
fn second_line(bytes: &[u8]) -> Option<&[u8]> {
    let line = bytes.split(|b| *b == b'\n').nth(1)?;
    Some(line.strip_suffix(b"\r").unwrap_or(line))
}

/// Writes [`PRE_COMMIT_V1`] as `<root>\.git\hooks\pre-commit`, create-new
/// ([`fsops::write_git_hook_new`]).
pub(crate) async fn write_hook(root: PathBuf) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || fsops::write_git_hook_new(&root, PRE_COMMIT_V1.as_bytes()))
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(format!("the call stopped: {e}"))))
}

/// `workspace.create`'s hook step (module docs): the hook is written only when it is
/// [`HookState::Missing`]; a warning when its state can't be read or the write fails.
async fn install_hook(store: &Store, git_env: &[(OsString, OsString)]) -> Option<String> {
    if !store.root().join(".git").exists() {
        return None;
    }
    let state = match store.repo_config(git_env, GIT_RUN_LIMIT).await {
        Ok(config) => hook_state(store, config.hooks_path.as_deref()).await,
        Err(GitFailure::Run(e)) => Err(e.why("git config")),
        Err(GitFailure::Said(said)) => Err(format!("`git config` failed: {said}")),
    };
    let why = match state {
        Ok(HookState::Missing) => match write_hook(store.root().to_path_buf()).await {
            Ok(()) => return None,
            Err(e) => e.to_string(),
        },
        Ok(_) => return None,
        Err(why) => why,
    };
    Some(format!(
        "LILITH's pre-commit size guard wasn't installed in .git\\hooks ({why}). Run lil \
         doctor to install it."
    ))
}

fn today(hub: &WorkspaceHub) -> String {
    let secs = hub
        .clock()
        .utc_now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
    lil_schema::time::date(secs)
}

/// Step 4: the new workspace's files, through its store, `lilith.yaml` last. Files that
/// exist keep their content (`.gitignore` and `.gitattributes` gain the entries they lack, and
/// `.gitattributes` the LFS baseline block, as `who`'s write; a broken block is left as it is,
/// with a warning). Then, for your own create (`who` is [`Writer::Owner`]) only, the
/// pre-commit hook, when the folder holds `.git`: a warning when it can't be installed.
async fn write_layout(
    t: &Tools,
    ws: &WorkspaceRef,
    name: &str,
    trace_id: &str,
    who: Writer,
) -> Result<Vec<String>, ErrorBody> {
    let open = t.hub.open(ws).await.map_err(|mut e| {
        e.trace_id = trace_id.to_string();
        e
    })?;
    if open.access == Access::ReadOnly {
        return Err(StoreError::ReadOnly.to_error(trace_id));
    }
    let store = &open.store;
    let today = today(&t.hub);
    let rel = |p: &str| WsPath::parse(p).expect("the workspace layout paths are valid");
    let error = |e: StoreError| e.to_error(trace_id);
    let keep_or = |new: String| {
        move |current: &str| -> Result<String, StoreError> {
            Ok(if current.is_empty() {
                new.clone()
            } else {
                current.to_string()
            })
        }
    };
    let project = new_project_yaml(GALLERY, "Gallery", "gallery", &today);
    store
        .edit_text(
            &rel("projects/gallery/project.yaml"),
            &keep_or(project),
            Writer::Other,
        )
        .await
        .map_err(error)?;
    let progress = PROGRESS_TEMPLATE.replace("<name>", "Gallery");
    store
        .edit_text(
            &rel("projects/gallery/progress.md"),
            &keep_or(progress),
            Writer::Other,
        )
        .await
        .map_err(error)?;
    store
        .edit_text(
            &rel(".gitignore"),
            &|current| Ok(with_lines(current, &GITIGNORE_ENTRIES)),
            Writer::Other,
        )
        .await
        .map_err(error)?;
    store
        .edit_text(
            &rel(".gitattributes"),
            &|current| Ok(with_lines(current, &[GITATTRIBUTES_ENTRY])),
            Writer::Other,
        )
        .await
        .map_err(error)?;
    let broken = AtomicBool::new(false);
    store
        .edit_text(
            &rel(".gitattributes"),
            &|current| {
                broken.store(lfs_block(current) == LfsBlock::Broken, Ordering::Relaxed);
                Ok(with_lfs_block(current))
            },
            who,
        )
        .await
        .map_err(error)?;
    let mut warnings = Vec::new();
    if broken.load(Ordering::Relaxed) {
        warnings.push(BROKEN_BLOCK_WARNING.to_string());
    }
    store
        .edit_text(
            &rel(WORKSPACE_FILE),
            &keep_or(new_workspace_yaml(name, &today, &ws.id)),
            Writer::Other,
        )
        .await
        .map_err(error)?;
    // The hook is an executable git runs on every commit: only your own create installs it
    // (P4b-R31, plan 4b audit); for anyone else `lil doctor` offers it, and asks you.
    if who == Writer::Owner {
        warnings.extend(install_hook(store, &t.git_env).await);
    }
    Ok(warnings)
}

/// After `suite.toml` named `new` the default: `{kind: "default_changed"}` on the `workspace`
/// topic, and every other open workspace is let go of (it closes once no call holds it): the core
/// serves only the default, and an old one whose folder is gone is no `old` here. Nothing when the
/// default didn't change. The caller holds [`Tools::switching`].
async fn default_switched(
    t: &Tools,
    ctx: &CallCtx,
    old: Option<&WorkspaceRef>,
    new: &WorkspaceRef,
) {
    if old.is_some_and(|o| o.id == new.id) {
        return;
    }
    ctx.events.publish(
        "workspace",
        json!({"kind": "default_changed", "id": new.id, "path": new.path.display().to_string()}),
    );
    t.hub.close_others(&new.id).await;
}

/// After a registration moved from the gone folder `from` to `ws` (ruling R4): the hub lets go
/// of what it had open under the id, at the old path, so the next open is at the new one.
async fn moved(t: &Tools, ws: &WorkspaceRef, from: Option<&str>) {
    if let Some(from) = from {
        tracing::info!(workspace = %ws.path.display(), from, id = %ws.id, "a moved workspace's registration followed it");
        t.hub.close(&ws.id).await;
    }
}

/// After a failed create: the workspace's open (its `core.lock` and `state.db`) is let go of
/// unless it is the default workspace, which the core serves anyway.
async fn close_unless_default(t: &Tools, ws: &WorkspaceRef) {
    t.hub.refresh_default();
    if t.hub.default_id().as_deref() != Some(ws.id.as_str()) {
        t.hub.close(&ws.id).await;
    }
}

/// The folders `ensure_dir` will make for `path`: `path` and each parent that isn't there,
/// deepest first. Only `NotFound` says a folder is missing; any other answer counts as there,
/// so the cleanup never removes what it can't be sure the call made.
fn missing_folders(path: &Path) -> Vec<PathBuf> {
    path.ancestors()
        .take_while(|p| {
            !p.as_os_str().is_empty()
                && matches!(std::fs::metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        })
        .map(Path::to_path_buf)
        .collect()
}

/// Takes back the folders `workspace.create` made (`made`, deepest first) when a later check
/// refuses the call. Each only while it is empty: `RemoveDirectoryW` refuses one that isn't,
/// so nothing is ever deleted (CORE-110). A link at a path is removed as a link
/// (`RemoveDirectoryW` never follows it), never its target. Best effort.
fn discard_new_folders(made: &[PathBuf]) {
    for folder in made {
        let _ = fsops::remove_empty_dir(folder);
    }
}

/// For a caller that isn't `ui:*` or `cli`, the folder `path` judged on its text before
/// anything looks it up (`lil_platform::paths::may_hand_on`, with no folder a network path may
/// lie in): only you register a workspace on a share. A network path, a mapped drive, a device
/// name, a `\\?\` spelling or a stray `:` is `store.path_invalid`.
///
/// # Errors
/// `store.path_invalid` for a path the text rule refuses.
fn agent_text_rule(ctx: &CallCtx, path: &str) -> Result<(), ErrorBody> {
    if matches!(ctx.session.caller, CallerKind::Ui(_) | CallerKind::Cli)
        || lil_platform::paths::may_hand_on(path, lil_platform::fs::drive_kind, Vec::new)
    {
        return Ok(());
    }
    Err(StoreError::PathInvalid {
        path: path.to_string(),
        why: "an agent registers only a folder on this PC, judged by the path's text (no \
              network path, mapped drive, device name, \\\\?\\ spelling or stray ':'); register \
              it from the app"
            .to_string(),
    }
    .to_error(&ctx.trace_id))
}

/// `workspace.create`'s body (module docs).
async fn create(
    t: &Tools,
    ctx: &CallCtx,
    args: WorkspaceCreateArgs,
) -> Result<(WorkspaceCreateResult, String), ErrorBody> {
    let trace_id = ctx.trace_id.as_str();
    agent_text_rule(ctx, &args.path)?;
    // 1. Absolute, and seen by the guard before anything exists.
    let abs = absolute(&args.path, trace_id)?;
    check_workspace(&abs);
    // 2.
    if let Some(e) = instruction_refusal(&args.path, &abs, trace_id) {
        return Err(e);
    }
    if let Some(why) = refusal(&abs, &t.env) {
        return Err(path_invalid(&args.path, &why, trace_id));
    }
    let dir = abs.clone();
    let made = {
        let probe = abs.clone();
        tokio::task::spawn_blocking(move || missing_folders(&probe))
            .await
            .unwrap_or_default()
    };
    tokio::task::spawn_blocking(move || fsops::ensure_dir(&dir))
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(format!("the call stopped: {e}"))))
        .map_err(|e| {
            path_invalid(
                &args.path,
                &format!("the folder can't be created ({e})"),
                trace_id,
            )
        })?;
    // The fail point stands for a change between the two checks (the race the second check is
    // for); an error from it is the folder failing at that moment.
    let ws = t
        .hub
        .failpoints()
        .hit("workspace.after_create")
        .map_err(|e| {
            path_invalid(
                &args.path,
                &format!("the folder can't be used ({e})"),
                trace_id,
            )
        })
        .and_then(|()| resolve(&abs, &args.path, trace_id));
    let ws = match ws {
        Ok(ws) => ws,
        Err(e) => {
            discard_new_folders(&made);
            return Err(e);
        }
    };
    // The long form too: an 8.3 short name (`CLAUDE~1`) is only told apart by it.
    if let Some(e) = instruction_refusal(&args.path, &ws.path, trace_id) {
        discard_new_folders(&made);
        return Err(e);
    }
    if let Some(why) = refusal(&ws.path, &t.env) {
        discard_new_folders(&made);
        return Err(path_invalid(&args.path, &why, trace_id));
    }
    let mut warnings = volume_warnings(t.probe.as_ref(), &ws.path);
    // 3. and 4.
    let created = workspace_file_in(&ws.path).is_none();
    let ws = if created {
        ws
    } else {
        let (ws, copied) = adopt(t, ws, trace_id).await?;
        warnings.extend(copied);
        // Whether this call makes it the default, and so opens it (step 5).
        let opens = args.default.unwrap_or_else(|| {
            t.hub.refresh_default();
            t.hub.default_ref().is_none()
        });
        warnings.extend(fill_restored(t, &ws, opens, trace_id).await?);
        ws
    };
    if created {
        let name = args.name.clone().unwrap_or_else(|| {
            ws.path.file_name().map_or_else(
                || "Workspace".to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        });
        match write_layout(t, &ws, &name, trace_id, Writer::of(&ctx.session.caller)).await {
            Ok(layout_warnings) => warnings.extend(layout_warnings),
            Err(e) => {
                let _switching = t.switching.lock().await;
                close_unless_default(t, &ws).await;
                return Err(e);
            }
        }
    }
    // 5.
    let switching = t.switching.lock().await;
    t.hub.refresh_default();
    let old = t.hub.default_ref();
    let make_default = args.default.unwrap_or(old.is_none());
    let registered =
        match register_workspace_moving(&t.env, &ws.path, make_default, t.hub.failpoints()).await {
            Ok(registered) => registered,
            Err(e) => {
                close_unless_default(t, &ws).await;
                return Err(e.to_error(trace_id));
            }
        };
    moved(t, &ws, registered.moved_from.as_deref()).await;
    t.hub.refresh_default();
    let default = t.hub.default_id().as_deref() == Some(ws.id.as_str());
    if default {
        default_switched(t, ctx, old.as_ref(), &ws).await;
    } else {
        t.hub.close(&ws.id).await;
    }
    drop(switching);
    let path = ws.path.display().to_string();
    let summary = if created {
        format!("workspace created at {path}")
    } else {
        format!("workspace registered at {path}")
    };
    tracing::info!(workspace = %path, created, default, "workspace.create");
    Ok((
        WorkspaceCreateResult {
            id: ws.id,
            path,
            created,
            default,
            warnings,
        },
        summary,
    ))
}

/// `workspace.set_default`'s body (module docs).
async fn set_default(
    t: &Tools,
    ctx: &CallCtx,
    args: SetDefaultArgs,
) -> Result<(SetDefaultResult, String), ErrorBody> {
    let trace_id = ctx.trace_id.as_str();
    agent_text_rule(ctx, &args.path)?;
    let abs = absolute(&args.path, trace_id)?;
    check_workspace(&abs);
    if let Some(e) = instruction_refusal(&args.path, &abs, trace_id) {
        return Err(e);
    }
    if workspace_file_in(&abs).is_none() {
        return Err(path_invalid(
            &args.path,
            &format!("it has no {WORKSPACE_FILE}; `lil workspace init` creates a workspace"),
            trace_id,
        ));
    }
    let ws = resolve(&abs, &args.path, trace_id)?;
    if let Some(e) = instruction_refusal(&args.path, &ws.path, trace_id) {
        return Err(e);
    }
    let mut warnings = volume_warnings(t.probe.as_ref(), &ws.path);
    let (ws, copied) = adopt(t, ws, trace_id).await?;
    warnings.extend(copied);
    warnings.extend(fill_restored(t, &ws, true, trace_id).await?);
    // Only a test's barrier: an error from it changes nothing.
    let _ = t.hub.failpoints().hit("workspace.before_switch");
    let switching = t.switching.lock().await;
    t.hub.refresh_default();
    let old = t.hub.default_ref();
    let registered = register_workspace_moving(&t.env, &ws.path, true, t.hub.failpoints())
        .await
        .map_err(|e| e.to_error(trace_id))?;
    moved(t, &ws, registered.moved_from.as_deref()).await;
    t.hub.refresh_default();
    default_switched(t, ctx, old.as_ref(), &ws).await;
    drop(switching);
    let path = ws.path.display().to_string();
    tracing::info!(workspace = %path, "workspace.set_default");
    let summary = format!("default workspace: {path}");
    Ok((
        SetDefaultResult {
            id: ws.id,
            path,
            warnings,
        },
        summary,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: ARCH-094
    fn refuse_inside_rejects_the_install_folder_and_below() {
        let install = Path::new(r"C:\Programs\LILITHSuite");
        for refused in [
            r"C:\Programs\LILITHSuite",
            r"C:\Programs\LILITHSuite\",
            r"C:\Programs\LILITHSuite\ws",
            r"C:\Programs\LILITHSuite\a\Ünïcödé space",
            r"c:\programs\lilithsuite\Ws",
        ] {
            let why = refuse_inside(Path::new(refused), Some(install))
                .expect_err(&format!("{refused} was accepted"));
            assert!(why.contains("install folder"), "{why}");
        }
        for accepted in [
            r"C:\Programs\LILITHSuite2",
            r"C:\Programs\Other",
            r"C:\Programs",
            r"D:\LILITHSuite",
        ] {
            assert_eq!(
                refuse_inside(Path::new(accepted), Some(install)),
                Ok(()),
                "{accepted}"
            );
        }
        assert_eq!(refuse_inside(install, None), Ok(()));
    }

    #[test] // spec: CORE-040
    fn with_lines_appends_only_what_is_missing_in_the_files_line_ending() {
        assert_eq!(with_lines("", &["a", "b"]), "a\nb\n");
        assert_eq!(with_lines("a\n", &["a", "b"]), "a\nb\n");
        assert_eq!(with_lines("x", &["a"]), "x\na\n");
        assert_eq!(with_lines("x\r\ny\r\n", &["a"]), "x\r\ny\r\na\r\n");
        assert_eq!(with_lines("a  \r\nb\r\n", &["a", "b"]), "a  \r\nb\r\n");
    }

    #[test] // spec: CORE-040, ARCH-096
    fn gitignore_entries_name_lilith() {
        use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_DIR};
        assert_eq!(GITIGNORE_ENTRIES[0], ".lilith/");
        assert_eq!(GITIGNORE_ENTRIES[0], format!("{WORKSPACE_DIR}/"));
        assert!(
            !GITIGNORE_ENTRIES.contains(&format!("{LEGACY_WORKSPACE_DIR}/").as_str()),
            "the legacy folder is never written into a new .gitignore"
        );
        // A legacy workspace's `.gitignore` keeps its old line and only gains the new one.
        let legacy = format!("{LEGACY_WORKSPACE_DIR}/\n.trash/\n");
        let out = with_lines(&legacy, &GITIGNORE_ENTRIES);
        assert!(out.starts_with(&legacy), "{out}");
        assert!(out.lines().any(|l| l == ".lilith/"), "{out}");
    }

    /// The hook is LF only (`sh` reads a CR as part of a word), Git for Windows runs it (line
    /// 1 `#!/bin/sh`), and `lil doctor` recognises it (line 2, PF-31).
    #[test] // spec: ARCH-086
    fn the_hook_is_lf_with_its_shebang_and_marker() {
        assert!(!PRE_COMMIT_V1.contains('\r'));
        let mut lines = PRE_COMMIT_V1.split('\n');
        assert_eq!(lines.next(), Some("#!/bin/sh"));
        assert_eq!(lines.next(), Some(PRE_COMMIT_MARKER));
        assert_eq!(PRE_COMMIT_MARKER, "# lilith-pre-commit v1");
        assert!(PRE_COMMIT_V1.ends_with("exit 0\n"));
    }
}
