//! The trash (ARCH-058, CORE-037, CORE-110) and the core's retention maintenance (CORE-032).
//!
//! [`Store::trash`] moves a file or folder to
//! `<ws>\.trash\<YYYY-MM-DD>\<te_16hex>\payload\<original name>` and writes `restore.json`
//! beside `payload`: `{"entry_id", "original_path", "moved_utc", "purge_after", "reason",
//! "sha256"?}`. `original_path` is workspace-relative with `/` separators, and `purge_after`
//! is 30 days after `moved_utc`. The record is written first, so a payload never sits in the
//! trash without one; a move that fails takes the record back out.
//!
//! [`Store::trash_restore`] moves the payload back to its original path, never over a file
//! that is there now (`trash.restore_conflict`), and sets the read-only attribute again on
//! every restored file under `projects/*/assets/*/v<semver>/` (CORE-026); for a whole asset
//! folder, a sealed file its manifest's `hashes` lists is made read-only only where its SHA-256
//! still matches (CORE-157), and a mismatch is logged and left as it is. The entry leaves the
//! trash right after the move (the commit point), and read-only is re-applied after that, so a
//! crash while re-sealing never leaves a listed entry without a payload (audit L-1); a crash
//! there leaves some sealed files writable, unmodified, as a re-seal that fails does (logged).
//! [`Store::trash_restore_to`] restores under another name in the same folder ("restore as…",
//! CORE-037), optionally rewriting a restored file's bytes (a resource's new id): the payload is
//! first claimed (moved to `.restoring-<name>` in its entry, retried while something holds it,
//! else `store.busy` with nothing changed), the rewritten bytes are written as a new file at the
//! target (never over one), and only then does the entry go; a failed write moves the payload
//! back.
//!
//! **A whole asset** (CORE-157, ruling PF-12): `asset.trash` moves `projects/<p>/assets/<a>`
//! with [`Store::trash`] and the reason [`ASSET_TRASH_REASON`], as one entry, sealed version
//! folders included and unmodified. That reason on exactly an asset folder is the one exception
//! to ruling P3-R7 (owner decision 2026-11-07): the asset's own locked files move with it,
//! unmodified, as part of the one entry, and come back unmodified, `locks` entries intact, on
//! restore; the confirmation card warns about them (`ConfirmFacts.locked`). Every other trash of
//! a folder holding a locked path stays refused (a folder an agent deletes, a project, part of
//! an asset). Right after the move the fail point `store.after_asset_trash` is hit (before the
//! index hears of it). After a crash there, the next maintenance pass (right
//! after the workspace opens) tells the index the folder is gone, so its rows go rather than
//! stay as `missing`.
//!
//! [`Store::maintenance`], which the core runs in the background, right after a workspace
//! opens and then every 24 hours ([`Store::maintenance_until`] stops between entries and
//! assets once the workspace closes):
//! - purges the entries whose `purge_after` has passed. This purge is one of the only hard
//!   deletes in `lil-core` (CORE-110), with stale temps and settled backups, empty staging
//!   handles, a failed seal's own copies and the index rebuild. `fsops::remove_dir_all` clears
//!   the read-only attribute first, so a sealed payload is purged too. An entry's `payload`
//!   is first renamed to `payload.purging` in one step, retried while a file in it is held
//!   (`Store::fs_retry_move`); until it is, the entry stays whole and restorable. From then on
//!   the entry is being purged: not listed, not restorable (so no restore brings back part of
//!   it), and finished by the next pass if this one stops. The renamed folder goes, then any
//!   stray file in the entry folder, and `restore.json` last, only once the rest is gone: the
//!   record is the entry's commit marker, so a purge stopped part-way leaves an entry that the
//!   next pass still finds. A folder an older purge left with neither record nor payload is
//!   removed once its day is 30 days past. An entry whose record can't be read, or is a cloud-only placeholder (never
//!   downloaded), is kept;
//! - moves the folders of `rejected` runs to the trash 90 days after their version's sign-off
//!   date, unless `pinned` (CORE-032), and records `trashed_utc` on the run with
//!   `edit_manifest` (the one change I5 allows on a signed-off run). A run's sign-off date is
//!   the `signed_off.date` of the run signed off as its `rejected_at_version` (the version
//!   whose sign-off rejected it; for an automatic version an override replaced in its run's
//!   record, P4b-R38, the date in that version's snapshot), else as its `target_version`, or
//!   else of the first sign-off on or after the day the run was created (a sign-off with a
//!   confirmed bump seals another version than the run's target); a run with neither is
//!   kept. A due run whose folder is already in the trash without `trashed_utc` (the manifest
//!   edit failed, or the core stopped, after the move) gets the entry's `moved_utc` as its
//!   `trashed_utc`.
//!   Assets without a `candidates/` folder are skipped before their manifest is read.

use std::io;
use std::path::{Path, PathBuf};

use lil_protocol::codes;
use lil_schema::{CandidateRun, Manifest, ManifestView, Version};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::fsops;
use super::git_gate::GIT_WAIT;
use super::order::{list, version_folder};
use super::paths::{Writer, WsPath, alias_shaped, instruction_ok, long_rel, path_key, writable};
use super::versions::{SNAPSHOT, files_under, instruction_entry, set_readonly_all};
use super::write::{
    ChangeKind, Seen, Store, StoreError, StoreEvent, blocking, hash_file, link_refused, read_all,
    see,
};
use crate::events::{Op, PlacedSink};
use lil_platform::fs::Probe;

/// Days a trash entry is kept before it is purged (ARCH-058, CORE-037).
pub const TRASH_KEEP_DAYS: i64 = 30;
/// Days after its version's sign-off before a rejected run goes to the trash (CORE-032).
pub const REJECTED_KEEP_DAYS: i64 = 90;
/// The trash folder, workspace-relative.
pub const TRASH_DIR: &str = ".trash";
/// The `reason` of a whole asset moved to the trash by `asset.trash` (CORE-157).
pub const ASSET_TRASH_REASON: &str = "asset.trash";
/// The `reason` of an orphan moved to the trash (`orphan.trash`, CORE-038). With it, an entry
/// whose `original_path` is an orphaned staging entry ([`Store::trash_staging_orphan`]) is
/// restored to exactly that path, the one exception to the data folder refusal.
pub const ORPHAN_TRASH_REASON: &str = "orphan.trash";
/// A transform of a restored file's bytes ([`Store::trash_restore_to`]): a resource's new id
/// written inside the file (CORE-037). Its `Err` refuses the restore with `params.invalid`.
pub type RestoreRewrite = std::sync::Arc<dyn Fn(&[u8]) -> Result<Vec<u8>, String> + Send + Sync>;
/// The record beside each entry's payload.
pub(super) const RECORD: &str = "restore.json";
pub(super) const PAYLOAD: &str = "payload";
/// The name a purge renames an entry's `payload` folder to before it deletes it: an entry
/// holding it is being purged, so it is neither listed nor restorable, and the next pass
/// finishes it.
pub(super) const PURGING: &str = "payload.purging";
pub(super) const DAY: i64 = 86_400;

/// A trash entry's `restore.json` (Appendix E "Workspace areas").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TrashRecord {
    /// `te_<16 hex>`, also the name of the entry's folder.
    pub entry_id: String,
    /// Workspace-relative, `/` separators.
    pub original_path: String,
    /// RFC 3339 UTC.
    pub moved_utc: String,
    /// RFC 3339 UTC: `moved_utc` + 30 days.
    pub purge_after: String,
    pub reason: String,
    /// The file's SHA-256 (bare hex); absent for a folder or a cloud-only file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// What one [`Store::maintenance`] run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintenanceReport {
    /// The `entry_id`s of the purged trash entries.
    pub purged: Vec<String>,
    /// The deleted assets among them (reason [`ASSET_TRASH_REASON`], a whole asset folder):
    /// they left the trash for good, so their pick log copies can go (CORE-176).
    pub purged_assets: Vec<PurgedAsset>,
    /// The rejected run folders moved to the trash.
    pub runs_trashed: Vec<WsPath>,
}

/// A deleted asset whose trash entry was purged (CORE-176).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PurgedAsset {
    pub project: String,
    pub asset_id: String,
    /// When it went to the trash (RFC 3339 UTC, the entry's `moved_utc`).
    pub moved_utc: String,
}

impl PurgedAsset {
    /// The asset of `record`, when it is a deleted asset's entry.
    fn of(record: &TrashRecord) -> Option<PurgedAsset> {
        if record.reason != ASSET_TRASH_REASON {
            return None;
        }
        let rel = WsPath::parse(&record.original_path).ok()?;
        if !is_asset_folder(&rel) {
            return None;
        }
        let parts: Vec<&str> = record.original_path.split('/').collect();
        Some(PurgedAsset {
            project: parts[1].to_string(),
            asset_id: parts[3].to_string(),
            moved_utc: record.moved_utc.clone(),
        })
    }
}

/// A trash entry found on disk.
#[derive(Debug, Clone)]
pub(super) struct Entry {
    pub(super) dir: PathBuf,
    pub(super) day: PathBuf,
    pub(super) record: TrashRecord,
    /// Its payload was renamed to [`PURGING`]: a purge began and stopped before the end. It
    /// isn't listed or restorable; the next maintenance pass finishes it.
    pub(super) purging: bool,
}

/// Unix seconds of a `YYYY-MM-DD` date (the first ten characters of `s`), at 00:00 UTC.
fn parse_date(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = s.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let days_in = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => return None,
    };
    if d < 1 || d > days_in {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * DAY)
}

/// Unix seconds of an RFC 3339 UTC time `YYYY-MM-DDTHH:MM:SS[.fraction]Z`.
pub fn parse_rfc3339(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b.last() != Some(&b'Z') {
        return None;
    }
    match &b[19..b.len() - 1] {
        [] => {}
        [b'.', digits @ ..] if !digits.is_empty() && digits.iter().all(u8::is_ascii_digit) => {}
        _ => return None,
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = s.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    Some(parse_date(s)? + h * 3600 + mi * 60 + sec)
}

/// Whether `id` has the shape of an entry id, `te_<16 hex>`.
pub(super) fn is_entry_id(id: &str) -> bool {
    id.strip_prefix("te_")
        .is_some_and(|hex| hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Fails closed (`PermissionDenied`) when `<root>\.trash` is a link (a symbolic link, junction
/// or mount point): the trash would be somewhere the suite doesn't own, so nothing is listed,
/// restored, purged or moved into it (CORE-110). A trash that doesn't exist is fine.
pub(super) fn refuse_linked_trash(root: &Path, probe: &dyn Probe) -> io::Result<()> {
    refuse_link_at(&root.join(TRASH_DIR), probe)
}

/// Fails closed (`PermissionDenied`) when `trash`, a folder in the trash path (`.trash`, a day
/// folder, an entry folder or its `payload`), is a link; one that doesn't exist is fine.
pub(super) fn refuse_link_at(trash: &Path, probe: &dyn Probe) -> io::Result<()> {
    let id = match probe.identity(trash) {
        Ok(id) => id,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if id.attributes & 0x400 != 0
        && probe
            .reparse_tag(trash)?
            .is_some_and(lil_platform::fs::is_name_surrogate)
    {
        tracing::warn!(answered = true, trash = %trash.display(), "a folder in the trash path is a link, so the trash is not used; remove the link");
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "a folder in the trash path is a link, so the trash is not used; remove the \
                 link: {}",
                trash.display()
            ),
        ));
    }
    Ok(())
}

/// Every entry under `<root>\.trash` whose `restore.json` parses. Links are never followed,
/// and each `restore.json` goes through `probe.identity` first: a cloud-only placeholder (or a
/// link) is skipped, never read, so listing the trash never downloads anything. An entry
/// skipped is reported to `diagnostics` (`store.file_unusable`).
pub(super) fn entries(
    root: &Path,
    probe: &dyn Probe,
    diagnostics: &PlacedSink,
) -> io::Result<Vec<Entry>> {
    refuse_linked_trash(root, probe)?;
    let mut found = Vec::new();
    for day in list(&root.join(TRASH_DIR))?
        .into_iter()
        .filter(|d| d.folder)
    {
        for entry in list(&day.path)?.into_iter().filter(|e| e.folder) {
            let record = entry.path.join(RECORD);
            // Each entry's record is its own place's subject, so a pass is a good run of
            // reading that one record (QA-114).
            let diagnostics = diagnostics.file(&record.to_string_lossy());
            let parsed = match see(probe, &record, read_all) {
                Ok(Seen::Found(bytes)) => serde_json::from_slice::<TrashRecord>(&bytes).ok(),
                Ok(Seen::Placeholder) => {
                    tracing::warn!(entry = %entry.path.display(), "a trash entry whose restore.json is cloud-only is skipped; make it available offline to list it");
                    diagnostics.report(
                        &codes::STORE_FILE_UNUSABLE,
                        Op::of("trash.read_record"),
                        &format!("A trash entry's {RECORD} is only in the cloud, so the entry isn't listed; make it available offline to list it."),
                        json!({"entry": entry.name}),
                    );
                    continue;
                }
                _ => None,
            };
            match parsed {
                Some(record) => {
                    diagnostics.passed(&codes::STORE_FILE_UNUSABLE, Op::of("trash.read_record"));
                    found.push(Entry {
                        purging: lil_platform::fs::attributes(&entry.path.join(PURGING)).is_ok(),
                        dir: entry.path,
                        day: day.path.clone(),
                        record,
                    });
                }
                None if husk(&entry.path) => {
                    tracing::debug!(entry = %entry.path.display(), "a trash entry folder with neither record nor payload is left for the purge");
                }
                None => {
                    tracing::warn!(entry = %entry.path.display(), "a trash entry without a readable restore.json is kept as it is");
                    diagnostics.report(
                        &codes::STORE_FILE_UNUSABLE,
                        Op::of("trash.read_record"),
                        &format!("A trash entry has no {RECORD} that can be read, so it isn't listed and is kept as it is."),
                        json!({"entry": entry.name}),
                    );
                }
            }
        }
    }
    found.sort_by(|a, b| {
        (&a.record.moved_utc, &a.record.entry_id).cmp(&(&b.record.moved_utc, &b.record.entry_id))
    });
    Ok(found)
}

/// Whether `rel` is in a sealed version folder, `projects/<p>/assets/<a>/v<semver>/…`, or is
/// that folder.
pub fn in_version_folder(rel: &WsPath) -> bool {
    let parts: Vec<&str> = rel.as_str().split('/').collect();
    parts.len() >= 5
        && parts[0].eq_ignore_ascii_case("projects")
        && parts[2].eq_ignore_ascii_case("assets")
        && version_folder(parts[4]).is_some()
}

/// The name of the staging entry `rel` is: `.lilith/staging/<name>` (the data folder's name in
/// either case), else `None`.
pub fn staging_entry(rel: &WsPath) -> Option<&str> {
    let parts: Vec<&str> = rel.as_str().split('/').collect();
    (parts.len() == 3
        && parts[0].eq_ignore_ascii_case(lil_platform::names::WORKSPACE_DIR)
        && parts[1].eq_ignore_ascii_case("staging"))
    .then(|| rel.as_str().rsplit('/').next().unwrap_or_default())
}

/// The path `name` in `original`'s folder ("restore as…", CORE-037): one path component.
///
/// # Errors
/// `params.invalid` for a name with a separator, or `.`/`..`; `store.path_invalid` for a path
/// the workspace refuses.
pub(super) fn restore_name(original: &WsPath, name: &str) -> Result<WsPath, StoreError> {
    if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
        return Err(StoreError::Invalid(format!(
            "to is {name:?}: one name in the folder the entry came from, without / or \\"
        )));
    }
    match original.parent() {
        Some(dir) => WsPath::parse(&format!("{dir}/{name}")),
        None => WsPath::parse(name),
    }
}

/// Whether `rel` is exactly an asset folder, `projects/<p>/assets/<a>`.
fn is_asset_folder(rel: &WsPath) -> bool {
    let parts: Vec<&str> = rel.as_str().split('/').collect();
    parts.len() == 4
        && parts[0].eq_ignore_ascii_case("projects")
        && parts[2].eq_ignore_ascii_case("assets")
}

/// The manifest of the asset folder `dir` as found on disk ([`super::order::asset_manifests`]:
/// `<asset_id>.manifest.json` for one of `ids`, tried in order, else the first
/// `*.manifest.json` directly in it), the first that parses.
fn folder_manifest(probe: &dyn Probe, dir: &Path, ids: &[&str]) -> Option<ManifestView> {
    let names = super::order::asset_manifests(probe, dir, ids).ok()?;
    names.into_iter().find_map(|name| {
        let Ok(Seen::Found(bytes)) = see(probe, &dir.join(name), read_all) else {
            return None;
        };
        let text = std::str::from_utf8(&bytes).ok()?;
        Manifest::parse(text).ok().map(|(m, _)| m.view())
    })
}

/// Re-applies read-only to the sealed files of the restored asset folder `dir` (CORE-157): a
/// file in a version folder that the manifest's `hashes` lists is made read-only only when its
/// SHA-256 matches; any other file in a version folder (the snapshot, a legacy version's) is
/// made read-only as every restored sealed file is. `restored` is the folder's
/// workspace-relative path, `ids` the asset ids its manifest may be named after. A file whose
/// hash doesn't match is reported, not an error; whether one was is the answer.
fn reseal_asset_folder(
    probe: &dyn Probe,
    dir: &Path,
    restored: &WsPath,
    ids: &[&str],
    diagnostics: &PlacedSink,
) -> io::Result<bool> {
    let mut left_out = false;
    let hashes = folder_manifest(probe, dir, ids)
        .map(|v| v.hashes)
        .unwrap_or_default();
    for (inside, file) in files_under(dir)? {
        let rel = WsPath::from_disk(format!("{restored}/{inside}"));
        if !in_version_folder(&rel) {
            continue;
        }
        let listed = hashes
            .iter()
            .find(|(key, _)| path_key(key) == path_key(&inside))
            .and_then(|(_, value)| lil_schema::bare_sha256(value).map(str::to_ascii_lowercase));
        if let Some(want) = listed {
            let found = match see(probe, &file, hash_file)? {
                Seen::Found(h) => Some(h.sha256),
                _ => None,
            };
            if found.as_deref() != Some(want.as_str()) {
                tracing::warn!(path = %rel, "a restored sealed file doesn't match its recorded hash; it isn't made read-only");
                diagnostics.report(
                    &codes::STORE_SEAL_FAILED,
                    Op::new(RESEAL, restored.as_str()),
                    "A sealed file restored from the trash doesn't match the hash its manifest records, so it isn't made read-only again.",
                    json!({"path": rel.as_str()}),
                );
                left_out = true;
                continue;
            }
        }
        fsops::set_readonly(&file, true)?;
    }
    Ok(left_out)
}

/// The re-seal of a restore's sealed files, keyed on the path restored (QA-114): a restore
/// re-seals what it restored once, so its one clean re-seal settles that path.
const RESEAL: &str = "trash.restore.reseal";

/// The sign-off date (Unix seconds) that starts a rejected run's 90 days (module docs).
/// `overridden` adds the sign-offs whose runs' records an override replaced, as (version,
/// date) read from their snapshots.
fn signoff_date(
    view: &ManifestView,
    run: &CandidateRun,
    overridden: &[(Version, i64)],
) -> Option<i64> {
    let signed = || {
        view.candidate_runs
            .iter()
            .filter_map(|r| r.signed_off.as_ref())
            .filter_map(|s| parse_date(&s.date).map(|d| (s.version, d)))
            .chain(overridden.iter().copied())
    };
    // The sign-off that rejected it, which records its version on the run (Task 13).
    if let Some(rejecting) = run.rejected_at_version
        && let Some(d) = signed()
            .filter(|(v, _)| *v == rejecting)
            .map(|(_, d)| d)
            .min()
    {
        return Some(d);
    }
    if let Some(target) = run.target_version
        && let Some(d) = signed().filter(|(v, _)| *v == target).map(|(_, d)| d).min()
    {
        return Some(d);
    }
    match run.created.as_deref().and_then(parse_date) {
        Some(created) => signed().map(|(_, d)| d).filter(|d| *d >= created).min(),
        // No creation day: the latest sign-off, so a run is never trashed early.
        None => signed().map(|(_, d)| d).max(),
    }
}

/// Removes `path` if it is an empty folder; anything else (a folder that isn't empty, one
/// that is gone) is left as it is.
pub(super) fn remove_if_empty(path: &Path) {
    let _ = fsops::remove_empty_dir(path);
}

/// Takes an entry that holds no payload out of the trash again: its record, then its empty
/// folders (and the day's, when that is empty too).
pub(super) fn drop_empty_entry(dir: &Path, day: &Path) -> io::Result<()> {
    fsops::remove_file(&dir.join(RECORD))?;
    remove_if_empty(&dir.join(PAYLOAD));
    remove_if_empty(dir);
    remove_if_empty(day);
    Ok(())
}

/// The name a rewritten restore moves its payload to before it writes anything (review M-3):
/// `.restoring-<name>` beside it, in the entry's `payload` folder. A plain restore of an entry
/// left so by a crash still finds it (the entry's only payload).
pub(super) fn claimed_payload(payload: &Path) -> PathBuf {
    let name = payload
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    payload.with_file_name(format!(".restoring-{name}"))
}

/// Takes an entry restored with a rewrite out of the trash: its payload file `payload`, whose
/// bytes are now at the target with the new id, then the record and the empty folders.
pub(super) fn drop_rewritten_entry(payload: &Path, dir: &Path, day: &Path) -> io::Result<()> {
    fsops::remove_file(payload)?;
    drop_empty_entry(dir, day)
}

/// The purge of one entry (CORE-110): [`purge_payload`], then [`finish_purge`], in one try.
pub(super) fn purge_entry(
    root: &Path,
    probe: &dyn Probe,
    dir: &Path,
    day: &Path,
) -> io::Result<()> {
    purge_payload(root, probe, dir, day)?;
    finish_purge(root, probe, dir, day)
}

/// A purge's first step: the entry's `payload` folder is renamed to [`PURGING`] in one step,
/// then that folder is deleted (either already gone is fine). A file held in the payload makes
/// the rename fail, and the entry stays whole: listed and restorable. Once renamed, the entry
/// is being purged: no longer listed or restorable, so a restore can never bring back part of
/// it, and a delete that stops part-way is finished by the next pass. The record stays either
/// way.
///
/// The trash path is checked for links again right before the delete (`.trash`, the day, the
/// entry folder, its `payload` and the renamed folder), so a link made since the entries were
/// listed is never followed.
pub(super) fn purge_payload(
    root: &Path,
    probe: &dyn Probe,
    dir: &Path,
    day: &Path,
) -> io::Result<()> {
    let (payload, purging) = (dir.join(PAYLOAD), dir.join(PURGING));
    refuse_linked_trash(root, probe)?;
    refuse_link_at(day, probe)?;
    refuse_link_at(dir, probe)?;
    refuse_link_at(&payload, probe)?;
    refuse_link_at(&purging, probe)?;
    match lil_platform::fs::attributes(&payload) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => fsops::move_new(&payload, &purging)?,
    }
    match fsops::remove_dir_all(&purging) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    }
}

/// A purge's last step, once [`purge_payload`] is done: anything else left in the entry folder
/// (a stray temp; a stray link goes itself, never followed), then the record, the entry's
/// commit marker, then the empty entry folder and the day's folder when that is empty. It is
/// refused while the payload is still there, so the record never goes before the payload,
/// whatever order the folder lists them in; and a stray file that can't be removed leaves the
/// record too, so the entry is still listed and the next pass purges it. A record already gone
/// (a [`husk`]) is fine. The links are checked again as in [`purge_payload`].
pub(super) fn finish_purge(
    root: &Path,
    probe: &dyn Probe,
    dir: &Path,
    day: &Path,
) -> io::Result<()> {
    refuse_linked_trash(root, probe)?;
    refuse_link_at(day, probe)?;
    refuse_link_at(dir, probe)?;
    for payload in [PAYLOAD, PURGING] {
        match lil_platform::fs::attributes(&dir.join(payload)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
            Ok(_) => {
                return Err(io::Error::other(format!(
                    "the payload of {} is still there, so its {RECORD} stays",
                    dir.display()
                )));
            }
        }
    }
    const DIRECTORY: u32 = 0x10; // FILE_ATTRIBUTE_DIRECTORY
    for left in list(dir)? {
        if left.name.eq_ignore_ascii_case(RECORD) {
            continue;
        }
        if left.folder {
            fsops::remove_dir_all(&left.path)?;
        } else if lil_platform::fs::attributes(&left.path)? & DIRECTORY != 0 {
            // A linked folder (a junction, a directory symbolic link): the link itself goes,
            // and what it points to is never followed.
            fsops::remove_empty_dir(&left.path)?;
        } else {
            fsops::remove_file(&left.path)?;
        }
    }
    match fsops::remove_file(&dir.join(RECORD)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    fsops::remove_empty_dir(dir)?;
    remove_if_empty(day);
    Ok(())
}

/// The operation that purges one entry, keyed on its entry id: an entry purged is gone for
/// good, so that one success settles it.
pub(super) const PURGE: &str = "trash.purge";

/// The operation that lists the trash for husks, whole.
const LIST_HUSKS: &str = "trash.list_husks";

/// The operation that removes one husk, keyed on its entry id: a husk removed is gone for good,
/// so that one success settles it.
const CLEAR_HUSK: &str = "trash.clear_husk";

/// Reports what [`clear_husks`] met (`core.upkeep_failed`): a trash it couldn't list, or a husk
/// it couldn't remove, is logged and reported, and the next pass tries again; a trash listed
/// passes its operation, and a husk removed settles its own.
pub(super) fn report_husks(
    diagnostics: &PlacedSink,
    husks: io::Result<Vec<(String, io::Result<()>)>>,
) {
    let husks = match husks {
        Ok(husks) => husks,
        Err(e) => {
            tracing::warn!(error = %e, "the trash couldn't be searched for entry folders left without their record; the next run tries again");
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of(LIST_HUSKS),
                &format!("The trash couldn't be searched for entry folders left without their record; the next upkeep tries again: {e}"),
                json!({}),
            );
            return;
        }
    };
    diagnostics.passed(&codes::CORE_UPKEEP_FAILED, Op::of(LIST_HUSKS));
    for (entry, cleared) in husks {
        match cleared {
            Ok(()) => {
                diagnostics.settled(&codes::CORE_UPKEEP_FAILED, Op::new(CLEAR_HUSK, &entry));
            }
            Err(e) => {
                tracing::warn!(entry, error = %e, "a trash entry folder left without its record couldn't be removed; the next run tries again");
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::new(CLEAR_HUSK, &entry),
                    &format!("A trash entry folder left without its record couldn't be removed; the next upkeep tries again: {e}"),
                    json!({"entry": entry}),
                );
            }
        }
    }
}

/// Whether the entry folder `dir` is a husk: neither its record nor its payload is there. A
/// purge that stopped after the record went (before the record was the last file to go) left
/// such folders; they are never listed, and [`clear_husks`] removes them.
fn husk(dir: &Path) -> bool {
    let gone = |name: &str| {
        lil_platform::fs::attributes(&dir.join(name))
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
    };
    gone(RECORD) && gone(PAYLOAD)
}

/// Removes the husks (no record, no payload) among the entry folders under `<root>\.trash`
/// whose day is at least [`TRASH_KEEP_DAYS`] before `now_utc`, so a folder whose entry is still
/// being made today is never one of them. Returns each one met, by its entry id, with whether
/// it was removed; one that wasn't is tried again by the next pass.
///
/// # Errors
/// When the trash can't be listed.
pub(super) fn clear_husks(
    root: &Path,
    probe: &dyn Probe,
    now_utc: i64,
) -> io::Result<Vec<(String, io::Result<()>)>> {
    refuse_linked_trash(root, probe)?;
    let mut husks = Vec::new();
    for day in list(&root.join(TRASH_DIR))?
        .into_iter()
        .filter(|d| d.folder)
    {
        if parse_date(&day.name).is_none_or(|d| d + TRASH_KEEP_DAYS * DAY > now_utc) {
            continue;
        }
        for entry in list(&day.path)?.into_iter().filter(|e| e.folder) {
            if !is_entry_id(&entry.name) || !husk(&entry.path) {
                continue;
            }
            let cleared = purge_payload(root, probe, &entry.path, &day.path)
                .and_then(|()| finish_purge(root, probe, &entry.path, &day.path));
            if cleared.is_ok() {
                tracing::info!(entry = %entry.name, "a trash entry left without its record removed");
            }
            husks.push((entry.name, cleared));
        }
    }
    Ok(husks)
}

impl Store {
    /// Moves `rel` (a file or a folder) to the trash with `reason` (module docs). A sealed
    /// version folder, or anything in one, is never moved (CORE-026; it is refused as every
    /// write there is, also through an 8.3 name). A folder above versions, such as a whole
    /// asset, moves with its versions intact, and a restore makes their files read-only again.
    /// It waits at the git gate like every write (ARCH-083).
    ///
    /// # Errors
    /// `workspace.read_only`; `store.path_invalid` for the trash itself, either workspace data
    /// folder, `.git`, `registry/ledger.csv`, a sealed version folder or a path in one, by any
    /// name (an 8.3 short name too, or a long form that can't be read), or a link (also a
    /// linked folder on the way);
    /// `store.locked` for a path in its manifest's `locks`, by any name, or a folder holding one
    /// (ruling P3-R7: a whole asset or project too, except a whole asset with the reason
    /// [`ASSET_TRASH_REASON`], owner decision 2026-11-07, module docs); `store.git_busy` when git
    /// is still working after 60 s; `store.io` when there is nothing at `rel` or a file call fails (`store.busy` when
    /// it stays held, also a folder with a handle open inside it past the retries; nothing
    /// moves then).
    pub async fn trash(&self, rel: &WsPath, reason: &str) -> Result<TrashRecord, StoreError> {
        crate::write_gate::writing(self.trash_held(rel, reason)).await
    }

    /// [`Store::trash`], under the write gate's permit (ARCH-084).
    async fn trash_held(&self, rel: &WsPath, reason: &str) -> Result<TrashRecord, StoreError> {
        self.writable_store()?;
        let long = self.reserved_on_disk(rel, "moved to the trash").await?;
        // Moving a file away creates none: never refused for an instruction-file name, so the
        // other path rules run as for you (P4b-R29, m-i).
        writable(rel, Writer::Owner)?;
        writable(&long, Writer::Owner)?;
        self.check_locks(rel).await?;
        self.check_long_locks(rel, &long).await?;
        // A folder holding a locked path is never moved either (ruling P3-R7), except a whole
        // asset by `asset.trash`, whose locked files move with it unmodified (owner decision
        // 2026-11-07, module docs).
        if !(reason == ASSET_TRASH_REASON && is_asset_folder(&long)) {
            self.refuse_locks_within(rel, &long).await?;
        }
        // The long form doesn't see through a junction: a linked folder on the way could reach
        // a sealed folder, `.lilith\` or `.git\`. Attributes only.
        self.refuse_links(rel).await?;
        self.git_gate().wait_clear(GIT_WAIT).await?;
        self.trash_now(rel, reason).await
    }

    /// Moves the orphaned staging entry `rel` to the trash with [`ORPHAN_TRASH_REASON`]
    /// (CORE-038): `.lilith/staging/<name>`, a stray staging handle or a `seal-*` folder, that
    /// no live handle of this store holds ([`Store::orphans`] lists it). [`Store::trash`]
    /// refuses the workspace data folder; this is the one narrow way into it, and its entry is
    /// restored to exactly `rel`, never over anything ([`Store::trash_restore_to`]).
    ///
    /// # Errors
    /// `workspace.read_only`; `store.path_invalid` for any other path, a live handle, or a
    /// link; `store.git_busy`; `store.io` when there is nothing at `rel` or the move fails.
    pub async fn trash_staging_orphan(&self, rel: &WsPath) -> Result<TrashRecord, StoreError> {
        self.writable_store()?;
        let refused = |why: &str| StoreError::PathInvalid {
            path: rel.as_str().to_string(),
            why: why.to_string(),
        };
        // By its long name: an 8.3 alias of a live handle names the same folder.
        let long = self.long_staging_entry(rel).await?;
        // A handle is never issued over an existing entry (it is made with a new folder), so
        // an entry that isn't live now can't become live.
        if self.staging_live(rel, &long) {
            return Err(refused("a live staging handle holds it"));
        }
        self.refuse_links(&long).await?;
        self.git_gate().wait_clear(GIT_WAIT).await?;
        self.trash_now(&long, ORPHAN_TRASH_REASON).await
    }

    /// The long form of the staging entry `rel` (every 8.3 short component expanded), itself a
    /// staging entry ([`staging_entry`]).
    ///
    /// # Errors
    /// `store.path_invalid` when `rel` is no staging entry, or its long form can't be read or
    /// isn't one (fail closed).
    async fn long_staging_entry(&self, rel: &WsPath) -> Result<WsPath, StoreError> {
        let refused = |why: String| StoreError::PathInvalid {
            path: rel.as_str().to_string(),
            why,
        };
        if staging_entry(rel).is_none() {
            return Err(refused(
                "it is no entry of the workspace's staging folder".to_string(),
            ));
        }
        let (root, owned, probe) = (self.root().to_path_buf(), rel.clone(), self.probe().clone());
        let long = blocking(move || Ok(long_rel(&root, &owned, &|p| probe.long_form(p))))
            .await
            .map_err(|e| refused(format!("its long form can't be read: {e}")))??;
        if staging_entry(&long).is_none() {
            return Err(refused(format!(
                "its long form {long} is no entry of the workspace's staging folder"
            )));
        }
        Ok(long)
    }

    /// Whether a live staging handle holds the staging entry `rel`, by its name or by `long`'s.
    fn staging_live(&self, rel: &WsPath, long: &WsPath) -> bool {
        [rel, long]
            .iter()
            .filter_map(|r| staging_entry(r))
            .any(|name| self.is_live(name))
    }

    /// Ruling P3-R7: `store.locked` when a manifest `locks` entry (CORE-035) and `long`, the
    /// long form of `rel`, overlap: the entry is `long` or under it (a folder holding a locked
    /// path, a whole asset or project too), or `long` is under the entry. Both sides are long
    /// forms: each entry is resolved under its asset folder with `probe.long_form`, so one
    /// written as an 8.3 alias still counts. The error names the locked path (`rel` when it is
    /// under the entry). The manifest is never locked by its own list, and an entry that isn't
    /// a valid path is skipped with a warning; a manifest, a listing or a long form that can't
    /// be read refuses the trash (fail closed).
    async fn refuse_locks_within(&self, rel: &WsPath, long: &WsPath) -> Result<(), StoreError> {
        let parts: Vec<&str> = long.as_str().split('/').collect();
        if !parts[0].eq_ignore_ascii_case("projects")
            || (parts.len() >= 3 && !parts[2].eq_ignore_ascii_case("assets"))
        {
            return Ok(());
        }
        let assets = if parts.len() >= 4 {
            vec![parts[..4].join("/")]
        } else {
            self.assets_under(&parts).await?
        };
        let target = long.key();
        for asset in assets {
            // The path being trashed is never locked by its own list: a stray manifest that
            // doesn't parse can still be cleaned up (re-review N-3).
            for (manifest, locks) in self.asset_locks(&asset, Some(&[rel, long])).await? {
                let longs = self.long_lock_entries(&asset, &manifest, &locks).await?;
                for entry in longs {
                    let key = entry.key();
                    if key == target || key.starts_with(&format!("{target}/")) {
                        return Err(StoreError::Locked(entry));
                    }
                    if target.starts_with(&format!("{key}/")) {
                        return Err(StoreError::Locked(rel.clone()));
                    }
                }
            }
        }
        Ok(())
    }

    /// Restore only (ruling E2): `store.locked` naming `rel` when a manifest `locks` entry of
    /// the asset holding `long` (the long form of `rel`) could name a path the restore creates
    /// once it is back. Each entry is resolved as [`Store::long_lock_entries`] resolves it and
    /// walked side by side with `long`: a component matches while it is `long`'s component at
    /// that depth (by `path_key`; the part that exists is in long form on both sides, the part
    /// the restore creates compares as written). At the first component that doesn't match,
    /// the entry refuses when the restore creates names at that depth (the first component of
    /// `long` that doesn't exist on disk, or any depth below it, the restored payload's inside
    /// included) and that component or one after it has the 8.3 alias shape
    /// ([`alias_shaped`]): NTFS gives a restored name its short name only once it exists, so an
    /// alias that names nothing now may name it then. No name is compared with the alias. An
    /// entry that is `long` or a folder above it is the other lock checks' to refuse. Before
    /// anything moves; an error other than a missing component refuses (fail closed). A target
    /// that is an asset folder or above has no manifest on disk to read, so nothing is checked
    /// for it.
    async fn refuse_unresolved_aliases(
        &self,
        rel: &WsPath,
        long: &WsPath,
    ) -> Result<(), StoreError> {
        let parts: Vec<&str> = long.as_str().split('/').collect();
        if parts.len() < 5
            || !parts[0].eq_ignore_ascii_case("projects")
            || !parts[2].eq_ignore_ascii_case("assets")
        {
            return Ok(());
        }
        let asset = parts[..4].join("/");
        let mut entries = Vec::new();
        for (manifest, locks) in self.asset_locks(&asset, None).await? {
            entries.extend(self.long_lock_entries(&asset, &manifest, &locks).await?);
        }
        if entries.is_empty() {
            return Ok(());
        }
        let (root, probe, target) = (
            self.root().to_path_buf(),
            self.probe().clone(),
            long.clone(),
        );
        let conflict = blocking(move || {
            let target: Vec<&str> = target.as_str().split('/').collect();
            // The first depth where the restore creates a name: the first component of the
            // target that isn't on disk (its parents are made on the way).
            let mut created = target.len();
            let mut at = root.clone();
            for (depth, name) in target.iter().enumerate() {
                at.push(name);
                match probe.identity(&at) {
                    Ok(_) => {}
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                        ) =>
                    {
                        created = depth;
                        break;
                    }
                    Err(e) => return Err(e),
                }
            }
            for entry in &entries {
                let names: Vec<&str> = entry.as_str().split('/').collect();
                let diverges = names
                    .iter()
                    .zip(&target)
                    .take_while(|(a, b)| path_key(a) == path_key(b))
                    .count();
                if diverges < names.len()
                    && diverges >= created
                    && names[diverges..].iter().any(|n| alias_shaped(n))
                {
                    return Ok(Some(entry.clone()));
                }
            }
            Ok(None)
        })
        .await
        .map_err(|e| StoreError::io(rel, &e))?;
        if let Some(entry) = conflict {
            tracing::warn!(answered = true, path = %rel, entry = %entry, "a locks entry with an 8.3 alias that names nothing on disk could name this path once restored; the restore is refused");
            return Err(StoreError::Locked(rel.clone()));
        }
        Ok(())
    }

    /// The `locks` of every manifest of the asset folder `asset` (workspace-relative), each
    /// with its manifest's path: the folder's manifests as the index finds them
    /// ([`super::order::asset_manifests`], so a folder renamed outside the suite counts too,
    /// review I-1). A manifest that doesn't parse is `manifest.needs_repair` with its own
    /// message ([`StoreError::LocksUnreadable`]): its locks can't be known, so whatever asks
    /// fails closed. A manifest that is one of `skip` (the path being trashed) isn't read: it is
    /// never locked by its own list (re-review N-3).
    ///
    /// # Errors
    /// `manifest.needs_repair`; the store's read errors; `store.io` when the folder can't be
    /// listed.
    pub(crate) async fn asset_locks(
        &self,
        asset: &str,
        skip: Option<&[&WsPath]>,
    ) -> Result<Vec<(WsPath, Vec<String>)>, StoreError> {
        let at = WsPath::from_disk(asset.to_string());
        let (probe, dir) = (self.probe().clone(), at.abs(self.root()));
        let names = blocking(move || super::order::asset_manifests(probe.as_ref(), &dir, &[]))
            .await
            .map_err(|e| StoreError::io(&at, &e))?;
        let mut found = Vec::new();
        for name in names {
            let manifest = WsPath::from_disk(format!("{asset}/{name}"));
            if skip.is_some_and(|skip| skip.iter().any(|s| s.key() == manifest.key())) {
                continue;
            }
            let Some(bytes) = self.read(&manifest).await? else {
                continue;
            };
            let Some((m, _)) = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| Manifest::parse(t).ok())
            else {
                tracing::warn!(answered = true, manifest = %manifest, "a manifest that doesn't parse; its locks aren't known, so its folder isn't trashed");
                return Err(StoreError::LocksUnreadable(manifest));
            };
            found.push((manifest, m.view().locks));
        }
        Ok(found)
    }

    /// The asset folders, workspace-relative, under `parts`: `projects`, `projects/<p>` or
    /// `projects/<p>/assets` (links are never followed).
    async fn assets_under(&self, parts: &[&str]) -> Result<Vec<String>, StoreError> {
        let root = self.root().to_path_buf();
        let at = WsPath::from_disk(parts.join("/"));
        let parts: Vec<String> = parts.iter().map(|p| (*p).to_string()).collect();
        blocking(move || {
            let projects = if parts.len() == 1 {
                list(&root.join(&parts[0]))?
                    .into_iter()
                    .filter(|e| e.folder)
                    .map(|e| format!("{}/{}", parts[0], e.name))
                    .collect()
            } else {
                vec![format!("{}/{}", parts[0], parts[1])]
            };
            let mut assets = Vec::new();
            for project in projects {
                let dir = WsPath::from_disk(format!("{project}/assets")).abs(&root);
                for e in list(&dir)?.into_iter().filter(|e| e.folder) {
                    assets.push(format!("{project}/assets/{}", e.name));
                }
            }
            Ok(assets)
        })
        .await
        .map_err(|e| StoreError::io(&at, &e))
    }

    /// [`Store::trash`] after its checks. The wait for git may have been long, so a link on the
    /// way is looked for again.
    async fn trash_now(&self, rel: &WsPath, reason: &str) -> Result<TrashRecord, StoreError> {
        crate::write_gate::writing(self.trash_now_held(rel, reason)).await
    }

    /// [`Store::trash_now`], under the write gate's permit (ARCH-084).
    async fn trash_now_held(&self, rel: &WsPath, reason: &str) -> Result<TrashRecord, StoreError> {
        let abs = rel.abs(self.root());
        let _held = self.lock_path(rel).await;
        self.refuse_links(rel).await?;
        let (root, probe) = (self.root().to_path_buf(), self.probe().clone());
        blocking(move || refuse_linked_trash(&root, probe.as_ref()))
            .await
            .map_err(|e| StoreError::io(rel, &e))?;
        let seen = self
            .see_hash(&abs)
            .await
            .map_err(|e| StoreError::io(rel, &e))?;
        let folder = matches!(seen, Seen::Folder);
        let sha256 = match seen {
            Seen::Found(h) => Some(h.sha256),
            Seen::Folder | Seen::Placeholder => None,
            Seen::Link => return Err(link_refused(rel)),
            Seen::Missing => {
                return Err(StoreError::Io {
                    path: rel.as_str().to_string(),
                    why: "there is nothing at this path to move to the trash".to_string(),
                });
            }
        };
        let (dir, day, record) = self.new_entry(rel, reason, sha256).await?;
        let to = dir.join(PAYLOAD).join(rel.file_name());
        let (from, target) = (abs.clone(), to.clone());
        // A folder (a rejected run, a trashed folder) also retries error 5 (ruling Q19).
        let moved = self
            .fs_retry_move(Some("store.replace"), &abs, move || {
                fsops::move_new(&from, &target)
            })
            .await;
        if let Err(e) = moved {
            // Nothing moved: the record goes, and the empty folders with it.
            let (dir, day) = (dir.clone(), day.clone());
            let _ = blocking(move || {
                fsops::remove_file(&dir.join(RECORD))?;
                remove_if_empty(&dir.join(PAYLOAD));
                remove_if_empty(&dir);
                remove_if_empty(&day);
                Ok(())
            })
            .await;
            // A folder still refused with error 5 after the retries has a handle open inside
            // it (MS-FSA 2.1.5.15.12): it is held, `store.busy`, as a held file is.
            if lil_platform::fs::classify_move(&e, folder)
                == lil_platform::fs::RetryClass::SharingViolation
            {
                return Err(StoreError::Busy(rel.clone()));
            }
            return Err(StoreError::io(rel, &e));
        }
        tracing::info!(path = %rel, entry = %record.entry_id, "moved to the trash");
        if reason == ASSET_TRASH_REASON
            && let Err(e) = self.failpoints().hit("store.after_asset_trash")
        {
            tracing::info!(path = %rel, error = %e, "fail point store.after_asset_trash");
        }
        self.emit(vec![StoreEvent {
            path: rel.clone(),
            kind: ChangeKind::Removed,
            sha256: None,
            identity: None,
        }])
        .await;
        Ok(record)
    }

    /// A new trash entry for `rel` (module docs): its folder `<day>\<te_16hex>\` with an empty
    /// `payload` folder and its `restore.json`, written first; returns the entry's folder, the
    /// day's folder and the record. The payload is the caller's to put in.
    async fn new_entry(
        &self,
        rel: &WsPath,
        reason: &str,
        sha256: Option<String>,
    ) -> Result<(PathBuf, PathBuf, TrashRecord), StoreError> {
        let now = self.now_utc();
        let day = self
            .root()
            .join(TRASH_DIR)
            .join(lil_schema::time::date(now));
        for _ in 0..16 {
            let entry_id = self.ids().id("te");
            let record = TrashRecord {
                entry_id: entry_id.clone(),
                original_path: rel.as_str().to_string(),
                moved_utc: lil_schema::time::rfc3339(now),
                purge_after: lil_schema::time::rfc3339(now + TRASH_KEEP_DAYS * DAY),
                reason: reason.to_string(),
                sha256: sha256.clone(),
            };
            let text = serde_json::to_string_pretty(&record).map_err(|e| StoreError::Io {
                path: rel.as_str().to_string(),
                why: format!("the restore record can't be written: {e}"),
            })? + "\n";
            let (day_dir, dir, fp) = (day.clone(), day.join(&entry_id), self.failpoints().clone());
            let probe = self.probe().clone();
            let created = blocking(move || {
                fsops::ensure_dir(&day_dir)?;
                refuse_link_at(&day_dir, probe.as_ref())?;
                fsops::create_dir_new(&dir)?;
                fsops::ensure_dir(&dir.join(PAYLOAD))?;
                fsops::write_temp(&dir, RECORD, text.as_bytes(), &fp)?;
                Ok(dir)
            })
            .await;
            match created {
                Ok(dir) => return Ok((dir, day, record)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => {
                    let dir = day.join(&entry_id);
                    let _ = blocking(move || {
                        remove_if_empty(&dir.join(PAYLOAD));
                        remove_if_empty(&dir);
                        Ok(())
                    })
                    .await;
                    return Err(StoreError::io(rel, &e));
                }
            }
        }
        Err(StoreError::Io {
            path: TRASH_DIR.to_string(),
            why: "no free trash entry name".to_string(),
        })
    }

    /// Puts generated `bytes` in the trash as the file `name` of a new entry whose
    /// `original_path` is `original` and whose `reason` is `reason` (a deleted saved search or
    /// collection, `payload/collection-<id>.yaml`, CORE-155): [`Store::trash`]'s entry layout,
    /// record (`sha256` the bytes'), purge and restore listing, only the payload is written
    /// instead of moved. The record is written first; a payload write that fails takes it back
    /// out. Nothing in the workspace changes, and the payload's name is the store's own, so
    /// no workspace path is written (no write check applies to it). It waits at the git gate
    /// like every write (ARCH-083).
    ///
    /// # Errors
    /// `workspace.read_only`; `params.invalid` for a `name` that isn't one plain file name;
    /// `store.git_busy`; `store.io` when a file call fails (`store.disk_full`).
    pub async fn trash_bytes(
        &self,
        name: &str,
        bytes: &[u8],
        original: &WsPath,
        reason: &str,
    ) -> Result<TrashRecord, StoreError> {
        crate::write_gate::writing(self.trash_bytes_held(name, bytes, original, reason)).await
    }

    /// [`Store::trash_bytes`], under the write gate's permit (ARCH-084).
    async fn trash_bytes_held(
        &self,
        name: &str,
        bytes: &[u8],
        original: &WsPath,
        reason: &str,
    ) -> Result<TrashRecord, StoreError> {
        self.writable_store()?;
        if name.is_empty()
            || name.starts_with('.')
            || name.contains(['/', '\\', ':'])
            || name == RECORD
        {
            return Err(StoreError::Invalid(format!(
                "{name:?} is not a plain file name for a trash payload"
            )));
        }
        self.git_gate().wait_clear(GIT_WAIT).await?;
        let (root, probe) = (self.root().to_path_buf(), self.probe().clone());
        blocking(move || refuse_linked_trash(&root, probe.as_ref()))
            .await
            .map_err(|e| StoreError::io(original, &e))?;
        let sha256 = lil_schema::sha256_hex(bytes);
        let (dir, day, record) = self.new_entry(original, reason, Some(sha256)).await?;
        let tmp = format!(".{}.tmp", self.ids().id("tmp"));
        let (to, payload, fp) = (
            dir.join(PAYLOAD).join(name),
            bytes.to_vec(),
            self.failpoints().clone(),
        );
        let written = blocking(move || fsops::write_new_file(&to, &tmp, &payload, &fp)).await;
        if let Err(e) = written {
            // Nothing in the trash: the record goes, and the empty folders with it.
            let _ = blocking(move || drop_empty_entry(&dir, &day)).await;
            return Err(StoreError::io(original, &e));
        }
        tracing::info!(original = %original, entry = %record.entry_id, "generated bytes put in the trash");
        Ok(record)
    }

    /// The record and bytes of trash entry `entry_id`'s payload, which must be one file (a
    /// restore that merges the bytes into a file, CORE-155).
    ///
    /// # Errors
    /// `trash.unknown` for no such entry; `params.invalid` when the payload isn't one file;
    /// `store.io` when it can't be read (a cloud-only payload is never read).
    pub async fn trash_payload(
        &self,
        entry_id: &str,
    ) -> Result<(TrashRecord, Vec<u8>), StoreError> {
        let entry = self.find_entry(entry_id).await?;
        let (file, _) = self.payload_file(&entry).await?;
        let (probe, at) = (self.probe().clone(), file.clone());
        let original = WsPath::from_disk(entry.record.original_path.clone());
        let bytes = blocking(move || match see(probe.as_ref(), &at, read_all)? {
            Seen::Found(bytes) => Ok(bytes),
            _ => Err(io::Error::other("the payload can't be read")),
        })
        .await
        .map_err(|e| StoreError::io(&original, &e))?;
        Ok((entry.record, bytes))
    }

    /// Takes trash entry `entry_id` out of the trash after its payload's bytes were merged
    /// back into the workspace ([`Store::trash_payload`]; CORE-155), or after a delete that put
    /// them there was refused: its payload file, which must still hold `sha256`, then its record
    /// and empty folders. For a merge, the merge's edit is the commit point and this is a
    /// best-effort step after it (Appendix E): its caller reports a failure as a warning.
    ///
    /// # Errors
    /// `trash.unknown` for no such entry; `store.hash_conflict` when the payload's bytes
    /// changed; `store.io` when a file call fails.
    pub async fn trash_drop_merged(&self, entry_id: &str, sha256: &str) -> Result<(), StoreError> {
        crate::write_gate::writing(self.trash_drop_merged_held(entry_id, sha256)).await
    }

    /// [`Store::trash_drop_merged`], under the write gate's permit (ARCH-084).
    async fn trash_drop_merged_held(&self, entry_id: &str, sha256: &str) -> Result<(), StoreError> {
        self.writable_store()?;
        let entry = self.find_entry(entry_id).await?;
        let (file, rel) = self.payload_file(&entry).await?;
        let (probe, at, want) = (self.probe().clone(), file.clone(), sha256.to_string());
        let (dir, day) = (entry.dir.clone(), entry.day.clone());
        blocking(move || {
            match see(probe.as_ref(), &at, hash_file)? {
                Seen::Found(h) if h.sha256 == want => {}
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "the payload changed since it was read",
                    ));
                }
            }
            drop_rewritten_entry(&at, &dir, &day)
        })
        .await
        .map_err(|e| {
            if e.kind() == io::ErrorKind::InvalidData {
                StoreError::Changed {
                    path: rel.clone(),
                    expected: sha256.to_string(),
                    found: String::new(),
                }
            } else {
                StoreError::io(&rel, &e)
            }
        })?;
        tracing::info!(entry = %entry_id, "a merged trash entry left the trash");
        Ok(())
    }

    /// The payload file of `entry`, which must be its one item and a file, and its original
    /// path.
    async fn payload_file(&self, entry: &Entry) -> Result<(PathBuf, WsPath), StoreError> {
        let rel = WsPath::from_disk(entry.record.original_path.clone());
        let (dir, probe) = (entry.dir.join(PAYLOAD), self.probe().clone());
        let items = blocking(move || {
            refuse_link_at(&dir, probe.as_ref())?;
            list(&dir)
        })
        .await
        .map_err(|e| StoreError::io(&rel, &e))?;
        match items.as_slice() {
            [one] if !one.folder => Ok((one.path.clone(), rel)),
            _ => Err(StoreError::Invalid(format!(
                "the trash entry {} doesn't hold one file",
                entry.record.entry_id
            ))),
        }
    }

    /// After a crash between `asset.trash`'s move and the index hearing of it (the fail point
    /// `store.after_asset_trash`): every entry of `records` with the reason
    /// [`ASSET_TRASH_REASON`] whose asset folder has nothing on disk now is told to the change
    /// sink as removed again, so the index drops the asset's rows instead of keeping them as
    /// `missing` (CORE-157). A removal the index has already applied changes nothing. Each
    /// maintenance pass does it first, in the background, so no open waits for the trash.
    async fn settle_trashed_assets(&self, records: &[TrashRecord]) {
        let mut gone: Vec<WsPath> = Vec::new();
        for record in records.iter().filter(|r| r.reason == ASSET_TRASH_REASON) {
            let Ok(rel) = WsPath::parse(&record.original_path) else {
                continue;
            };
            if !is_asset_folder(&rel) || gone.contains(&rel) {
                continue;
            }
            let abs = rel.abs(self.root());
            let absent = blocking(move || {
                Ok(matches!(
                    lil_platform::fs::attributes(&abs),
                    Err(e) if e.kind() == io::ErrorKind::NotFound
                ))
            })
            .await
            .unwrap_or(false);
            if absent {
                gone.push(rel);
            }
        }
        if gone.is_empty() {
            return;
        }
        tracing::info!(count = gone.len(), "trashed assets settled in the index");
        self.emit(
            gone.into_iter()
                .map(|path| StoreEvent {
                    path,
                    kind: ChangeKind::Removed,
                    sha256: None,
                    identity: None,
                })
                .collect(),
        )
        .await;
    }

    /// The trash entries, oldest first. Entries whose record can't be read aren't listed (and
    /// are never purged), nor are entries being purged (module docs), which can't be restored
    /// either (`trash.unknown`).
    ///
    /// # Errors
    /// `store.io` when the trash can't be listed.
    pub async fn trash_list(&self) -> Result<Vec<TrashRecord>, StoreError> {
        let root = self.root().to_path_buf();
        let probe = self.probe().clone();
        let sink = self.diagnostics().clone();
        let found = blocking(move || entries(&root, probe.as_ref(), &sink))
            .await
            .map_err(|e| StoreError::io(&WsPath::from_disk(TRASH_DIR.to_string()), &e))?;
        Ok(found
            .into_iter()
            .filter(|e| !e.purging)
            .map(|e| e.record)
            .collect())
    }

    /// A rewritten restore's write (module docs): the claimed payload `claimed` read, rewritten
    /// and written as the new file `to_abs` (never over one); its SHA-256.
    async fn write_rewritten(
        &self,
        claimed: &Path,
        to_abs: &Path,
        rel: &WsPath,
        rewrite: &RestoreRewrite,
    ) -> Result<String, StoreError> {
        let (probe, at) = (self.probe().clone(), claimed.to_path_buf());
        let read = blocking(move || match see(probe.as_ref(), &at, read_all)? {
            Seen::Found(bytes) => Ok(bytes),
            _ => Err(io::Error::other("the payload can't be read")),
        })
        .await
        .map_err(|e| StoreError::io(rel, &e))?;
        let bytes = rewrite(&read).map_err(StoreError::Invalid)?;
        let sha256 = lil_schema::sha256_hex(&bytes);
        let tmp = format!(".{}.tmp", self.ids().id("tmp"));
        let (fp, to) = (self.failpoints().clone(), to_abs.to_path_buf());
        let written = blocking(move || {
            if lil_platform::fs::attributes(&to).is_ok() {
                return Err(io::Error::from_raw_os_error(183));
            }
            fsops::write_new_file(&to, &tmp, &bytes, &fp)
        })
        .await;
        match written {
            Ok(()) => Ok(sha256),
            Err(e) if e.raw_os_error().is_some_and(|c| c == 80 || c == 183) => {
                Err(StoreError::RestoreConflict(rel.clone()))
            }
            Err(e) => Err(StoreError::io(rel, &e)),
        }
    }

    /// The record of trash entry `entry_id`.
    ///
    /// # Errors
    /// `trash.unknown` for no such entry; `store.io` when the trash can't be listed.
    pub async fn trash_entry(&self, entry_id: &str) -> Result<TrashRecord, StoreError> {
        self.find_entry(entry_id).await.map(|e| e.record)
    }

    async fn find_entry(&self, entry_id: &str) -> Result<Entry, StoreError> {
        let unknown = || StoreError::TrashUnknown(entry_id.to_string());
        if !is_entry_id(entry_id) {
            return Err(unknown());
        }
        let root = self.root().to_path_buf();
        let probe = self.probe().clone();
        let sink = self.diagnostics().clone();
        let found = blocking(move || entries(&root, probe.as_ref(), &sink))
            .await
            .map_err(|e| StoreError::io(&WsPath::from_disk(TRASH_DIR.to_string()), &e))?;
        found
            .into_iter()
            .filter(|e| !e.purging)
            .find(|e| {
                e.dir
                    .file_name()
                    .is_some_and(|n| path_key(&n.to_string_lossy()) == path_key(entry_id))
            })
            .ok_or_else(unknown)
    }

    /// Moves trash entry `entry_id` back and returns the restored path (module docs): to its
    /// original path, or with `to` to the name `to` in the original's folder ("restore as…",
    /// CORE-037; `to` is one path component, `params.invalid` otherwise). With `rewrite`, the
    /// payload (a file) is read, rewritten and written as a new file at the target, and the
    /// entry goes only after that; a folder payload is then `params.invalid`. The entry's
    /// folder goes once it is empty.
    ///
    /// # Errors
    /// `workspace.read_only`; `trash.unknown` for no such entry; `trash.restore_conflict`
    /// (naming the target path) when something is at the target now; `params.invalid` for a
    /// bad `to`, or the rewrite's own refusal; `store.locked` when the target path (by any
    /// name) is in its manifest's `locks`; `store.path_invalid` when the target path is the
    /// trash, either workspace data folder, `.git`, the ledger, or any other path a write
    /// refuses (also through an 8.3 name); a `restore.json` edited by hand can name any of
    /// them. A path in a sealed version folder is the exception: it is restored, read-only
    /// again (module docs). Also `store.path_invalid` when a folder on the way to it is now a
    /// link. On every refusal the payload and `restore.json` stay in the trash, untouched.
    /// `store.path_invalid` (reason `instruction_surface`) when the target, by any name, or a
    /// file or folder in a folder payload, has a name Claude Code loads, unless `who` is you
    /// (CORE-040; in a sealed version folder too). `store.io` when a file call fails.
    ///
    /// An 8.3 alias in a `locks` entry names nothing while what it named is in the trash, and
    /// NTFS may give the restored name that alias again, so a `locks` entry that leaves the
    /// target's path where the restore creates names, with an alias-shaped component from
    /// there on, refuses the restore as `store.locked`. No name is compared with the alias, so
    /// such an entry may refuse a restore it would never name: write the long name in `locks`
    /// instead.
    pub async fn trash_restore_to(
        &self,
        entry_id: &str,
        to: Option<&str>,
        rewrite: Option<RestoreRewrite>,
        who: Writer,
    ) -> Result<WsPath, StoreError> {
        crate::write_gate::writing(self.trash_restore_to_held(entry_id, to, rewrite, who)).await
    }

    /// [`Store::trash_restore_to`], under the write gate's permit (ARCH-084).
    async fn trash_restore_to_held(
        &self,
        entry_id: &str,
        to: Option<&str>,
        rewrite: Option<RestoreRewrite>,
        who: Writer,
    ) -> Result<WsPath, StoreError> {
        self.writable_store()?;
        let entry = self.find_entry(entry_id).await?;
        let original = WsPath::parse(&entry.record.original_path)?;
        let rel = match to {
            None => original.clone(),
            Some(name) => restore_name(&original, name)?,
        };
        // A sealed path comes back only where it was sealed: never under another name.
        if to.is_some()
            && rel != original
            && (in_version_folder(&original) || in_version_folder(&rel))
        {
            return Err(StoreError::Invalid(format!(
                "{original} is in a sealed version folder, restored only under its own name"
            )));
        }
        // An orphaned staging entry (`trash_staging_orphan`) comes back to exactly where it was,
        // and nowhere else: the one exception to the data folder refusal below.
        let staging = entry.record.reason == ORPHAN_TRASH_REASON
            && staging_entry(&original).is_some()
            && rel == original
            && rewrite.is_none();
        if staging {
            let long = self.long_staging_entry(&rel).await?;
            if self.staging_live(&rel, &long) {
                return Err(StoreError::PathInvalid {
                    path: rel.as_str().to_string(),
                    why: "a live staging handle holds this name".to_string(),
                });
            }
        }
        // The trash's own refusals (by the long name too, so an 8.3 short name is refused like
        // the long one), then a write's, before anything moves; the entry stays as it is. A
        // sealed path is the one exception: it restores, read-only again (CORE-026).
        let long = if staging {
            rel.clone()
        } else {
            self.reserved_on_disk(&rel, "restored to").await?
        };
        if staging {
            // No manifest, lock or instruction file applies in the staging folder.
        } else if in_version_folder(&rel) {
            instruction_ok(&rel, who)?;
            instruction_ok(&long, who).map_err(|e| e.naming(&rel))?;
        } else {
            writable(&rel, who)?;
            writable(&long, who).map_err(|e| e.naming(&rel))?;
        }
        // Manifest `locks` (CORE-035), by the path as recorded and by its long form; a folder
        // with a locked entry beneath it now is never restored either (ruling P3-R7); nor a
        // path an entry's unresolved 8.3 alias could name once it is back.
        if !staging {
            self.check_locks(&rel).await?;
            self.check_long_locks(&rel, &long).await?;
            self.refuse_locks_within(&rel, &long).await?;
            self.refuse_unresolved_aliases(&rel, &long).await?;
        }
        let payload = {
            let dir = entry.dir.join(PAYLOAD);
            let probe = self.probe().clone();
            let items = blocking(move || {
                refuse_link_at(&dir, probe.as_ref())?;
                list(&dir)
            })
            .await
            .map_err(|e| StoreError::io(&rel, &e))?;
            let wanted = path_key(original.file_name());
            let named = items.iter().position(|i| path_key(&i.name) == wanted);
            match (named, items.len()) {
                (Some(i), _) => (items[i].path.clone(), items[i].folder),
                (None, 1) => (items[0].path.clone(), items[0].folder),
                _ => {
                    return Err(StoreError::Io {
                        path: rel.as_str().to_string(),
                        why: format!("the trash entry {entry_id} has no payload to restore"),
                    });
                }
            }
        };
        let (payload, payload_is_folder) = payload;
        // A folder brings back every name inside it: an instruction-file name only for you.
        if payload_is_folder && who != Writer::Owner {
            let dir = payload.clone();
            let found = blocking(move || instruction_entry(&dir))
                .await
                .map_err(|e| StoreError::io(&rel, &e))?;
            if let Some((inside, component)) = found {
                return Err(StoreError::InstructionSurface {
                    path: format!("{rel}/{inside}"),
                    component,
                });
            }
        }
        if rewrite.is_some() && payload_is_folder {
            return Err(StoreError::Invalid(format!(
                "the trash entry {entry_id} holds a folder; only a file is restored with a new id \
                 inside it"
            )));
        }
        // The move checks only its target: a linked folder above it would let it land outside
        // the workspace.
        self.refuse_links(&rel).await?;
        let target = rel.abs(self.root());
        let _held = self.lock_path(&rel).await;
        let (from, to_abs) = (payload.clone(), target.clone());
        let mut written_sha256 = None;
        let mut claimed_at: Option<PathBuf> = None;
        let moved = match rewrite {
            // A restored folder also retries error 5 (ruling Q19).
            None => {
                self.fs_retry_move(Some("store.replace"), &payload, move || {
                    if lil_platform::fs::attributes(&to_abs).is_ok() {
                        return Err(io::Error::from_raw_os_error(183));
                    }
                    if let Some(parent) = to_abs.parent() {
                        fsops::ensure_dir(parent)?;
                    }
                    fsops::move_new(&from, &to_abs)
                })
                .await
            }
            Some(rewrite) => {
                if lil_platform::fs::attributes(&to_abs).is_ok() {
                    return Err(StoreError::RestoreConflict(rel));
                }
                // The payload is claimed first (review M-3): moved to the store's own name in
                // the entry, retried while something holds it, then `store.busy` with nothing
                // changed. Held, it could otherwise not go once the rewritten file is written,
                // and the entry would stay to be restored a second time.
                let claimed = claimed_payload(&payload);
                let (held, claim) = (payload.clone(), claimed.clone());
                self.fs_retry_move(None, &payload, move || fsops::move_new(&held, &claim))
                    .await
                    .map_err(|e| StoreError::io(&original, &e))?;
                claimed_at = Some(claimed.clone());
                let written = self
                    .write_rewritten(&claimed, &to_abs, &rel, &rewrite)
                    .await;
                match written {
                    Ok(sha256) => {
                        written_sha256 = Some(sha256);
                        Ok(())
                    }
                    Err(e) => {
                        // Nothing restored: the payload goes back under its name.
                        let (claim, back) = (claimed.clone(), payload.clone());
                        let _ = blocking(move || fsops::move_new(&claim, &back)).await;
                        return Err(e);
                    }
                }
            }
        };
        match moved {
            Ok(()) => {}
            Err(e) if e.raw_os_error().is_some_and(|c| c == 80 || c == 183) => {
                return Err(StoreError::RestoreConflict(rel));
            }
            // A folder still refused with error 5 has a handle open inside it: `store.busy`.
            Err(e)
                if lil_platform::fs::classify_move(&e, payload_is_folder)
                    == lil_platform::fs::RetryClass::SharingViolation =>
            {
                return Err(StoreError::Busy(rel));
            }
            Err(e) => return Err(StoreError::io(&rel, &e)),
        }
        // The commit point: the entry leaves the trash right after the move, before the
        // re-seal (audit L-1). The re-seal hashes every listed sealed file, seconds for a large
        // asset, and a crash in it must never leave a listed entry with no payload (which would
        // block `asset.accept_move`); it only sets attributes, so it can run after. A rewritten
        // restore leaves the payload behind: it goes with the entry, now that its bytes are at
        // the target with the new id.
        let rewritten = claimed_at;
        let (dir, day) = (entry.dir.clone(), entry.day.clone());
        let cleaned = blocking(move || match rewritten {
            Some(file) => drop_rewritten_entry(&file, &dir, &day),
            None => drop_empty_entry(&dir, &day),
        })
        .await;
        if cleaned.is_ok() {
            self.diagnostics().passed(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("trash.restore.drop_record"),
            );
        }
        if let Err(e) = cleaned {
            tracing::warn!(entry = %entry_id, error = %e, "a restored trash entry's record stays");
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("trash.restore.drop_record"),
                &format!("A file came back from the trash, but its trash entry's record couldn't be removed: {e}"),
                json!({"entry": entry_id}),
            );
        }
        // Every restored file in a sealed version folder is read-only again, whether the
        // restored path is the file, its version folder, or a folder above it; a whole asset
        // folder's listed sealed files only where their hashes match (module docs).
        let (path, restored, probe) = (target.clone(), rel.clone(), self.probe().clone());
        let sink = self.diagnostics().clone();
        let ids = [
            rel.file_name().to_string(),
            original.file_name().to_string(),
        ];
        let sealed = blocking(move || {
            if in_version_folder(&restored) {
                return set_readonly_all(&path, true).map(|()| false);
            }
            if lil_platform::fs::attributes(&path)? & 0x10 == 0 {
                return Ok(false);
            }
            if is_asset_folder(&restored) {
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                return reseal_asset_folder(probe.as_ref(), &path, &restored, &ids, &sink);
            }
            for (inside, file) in files_under(&path)? {
                let rel = WsPath::from_disk(format!("{restored}/{inside}"));
                if in_version_folder(&rel) {
                    fsops::set_readonly(&file, true)?;
                }
            }
            Ok(false)
        })
        .await;
        // Sealed again with no file left out (a hash that didn't match is reported, not an
        // error): this restore's one re-seal settles it (QA-114).
        if matches!(sealed, Ok(false)) {
            self.diagnostics()
                .settled(&codes::STORE_SEAL_FAILED, Op::new(RESEAL, rel.as_str()));
        }
        if let Err(e) = sealed {
            tracing::warn!(path = %rel, error = %e, "a restored sealed file couldn't be made read-only again");
            let diagnostics = self.diagnostics();
            diagnostics.report(
                &codes::STORE_SEAL_FAILED,
                Op::new(RESEAL, rel.as_str()),
                &format!(
                    "A sealed file restored from the trash couldn't be made read-only again: {e}"
                ),
                json!({"path": rel.as_str()}),
            );
        }
        tracing::info!(path = %rel, entry = %entry_id, "restored from the trash");
        self.emit(vec![StoreEvent {
            path: rel.clone(),
            kind: ChangeKind::Created,
            sha256: written_sha256.or_else(|| entry.record.sha256.clone()),
            identity: None,
        }])
        .await;
        Ok(rel)
    }

    /// The core's own retention work at `now_utc` (Unix seconds; module docs): purges the
    /// trash entries whose `purge_after` has passed, and moves rejected runs to the trash 90
    /// days after their sign-off. A problem with one entry or asset is logged and the rest go
    /// on. It is [`Store::maintenance_until`] with a `stop` that never fires.
    ///
    /// # Errors
    /// `workspace.read_only`; `store.io` when the trash or the projects can't be listed.
    pub async fn maintenance(&self, now_utc: i64) -> Result<MaintenanceReport, StoreError> {
        self.maintenance_until(now_utc, &|| false).await
    }

    /// [`Store::maintenance`], checking `stop` before each trash entry and each asset: once it
    /// returns true the pass ends there with what it did so far (the core passes its
    /// workspace's "closed" flag, so a close never waits for a pass). A purge waiting out a held
    /// file gives up at its next pause once `stop` returns true; the entry stays whole for the
    /// next pass.
    ///
    /// # Errors
    /// As [`Store::maintenance`].
    pub async fn maintenance_until(
        &self,
        now_utc: i64,
        stop: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<MaintenanceReport, StoreError> {
        self.writable_store()?;
        let mut report = MaintenanceReport::default();
        let root = self.root().to_path_buf();
        let trash_rel = WsPath::from_disk(TRASH_DIR.to_string());

        // The purge.
        let found = {
            let root = root.clone();
            let probe = self.probe().clone();
            let sink = self.diagnostics().clone();
            blocking(move || entries(&root, probe.as_ref(), &sink))
                .await
                .map_err(|e| StoreError::io(&trash_rel, &e))?
        };
        // Trashed assets the index may still hold after a crash (module docs), before the
        // purge.
        let records: Vec<TrashRecord> = found.iter().map(|e| e.record.clone()).collect();
        self.settle_trashed_assets(&records).await;
        for entry in &found {
            if stop() {
                return Ok(report);
            }
            let record = self
                .diagnostics()
                .file(&entry.dir.join(RECORD).to_string_lossy());
            let Some(due) = parse_rfc3339(&entry.record.purge_after) else {
                tracing::warn!(entry = %entry.dir.display(), "a trash entry whose purge_after can't be read is kept");
                let diagnostics = record;
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE,
                    Op::of("trash.read_purge_date"),
                    &format!("A trash entry's {RECORD} has a purge date that can't be read, so the entry is kept."),
                    json!({"entry": entry.record.entry_id}),
                );
                continue;
            };
            record.passed(&codes::STORE_FILE_UNUSABLE, Op::of("trash.read_purge_date"));
            if now_utc < due && !entry.purging {
                continue;
            }
            let (dir, day) = (entry.dir.clone(), entry.day.clone());
            let (root, probe) = (root.clone(), self.probe().clone());
            // The payload first, retried while a file in it is held (a scanner, the indexer);
            // the record last, only once the payload is gone (module docs). Both under one
            // permit of the write gate (ARCH-084).
            let purged = crate::write_gate::writing(async {
                let from = dir.join(PAYLOAD);
                {
                    let (root, probe, dir, day) =
                        (root.clone(), probe.clone(), dir.clone(), day.clone());
                    self.fs_retry_move_until(None, &from, stop, move || {
                        purge_payload(&root, probe.as_ref(), &dir, &day)
                    })
                    .await?;
                }
                blocking(move || finish_purge(&root, probe.as_ref(), &dir, &day)).await
            })
            .await;
            match purged {
                Ok(()) => {
                    self.diagnostics().settled(
                        &codes::CORE_UPKEEP_FAILED,
                        Op::new(PURGE, &entry.record.entry_id),
                    );
                    tracing::info!(entry = %entry.record.entry_id, "trash entry purged");
                    report.purged.push(entry.record.entry_id.clone());
                    report.purged_assets.extend(PurgedAsset::of(&entry.record));
                }
                Err(e) => {
                    tracing::warn!(entry = %entry.dir.display(), error = %e, "a trash entry couldn't be purged; the next run tries again");
                    let diagnostics = self.diagnostics();
                    diagnostics.report(
                        &codes::CORE_UPKEEP_FAILED,
                        Op::new(PURGE, &entry.record.entry_id),
                        &format!("A trash entry past its date couldn't be removed; the next upkeep tries again: {e}"),
                        json!({"entry": entry.record.entry_id}),
                    );
                }
            }
        }
        // Entry folders an earlier purge left with neither record nor payload.
        if stop() {
            return Ok(report);
        }
        let husks = {
            let (root, probe) = (root.clone(), self.probe().clone());
            crate::write_gate::writing(blocking(move || {
                clear_husks(&root, probe.as_ref(), now_utc)
            }))
            .await
        };
        report_husks(self.diagnostics(), husks);
        // Every entry seen (purged in this pass or not), for runs whose folder went to the
        // trash without `trashed_utc`.
        let seen: Vec<TrashRecord> = found.into_iter().map(|e| e.record).collect();

        // Rejected runs.
        let projects = {
            let dir = root.join("projects");
            blocking(move || list(&dir))
                .await
                .map_err(|e| StoreError::io(&WsPath::from_disk("projects".to_string()), &e))?
        };
        for project in projects.into_iter().filter(|p| p.folder) {
            let assets = {
                let dir = project.path.join("assets");
                blocking(move || list(&dir)).await.unwrap_or_default()
            };
            for asset in assets.into_iter().filter(|a| a.folder) {
                if stop() {
                    return Ok(report);
                }
                // An asset without a `candidates/` folder has no run folder to move: its
                // manifest isn't even read.
                let candidates = asset.path.join("candidates");
                let has_runs = blocking(move || {
                    Ok(lil_platform::fs::attributes(&candidates).is_ok_and(|a| a & 0x10 != 0))
                })
                .await
                .unwrap_or(false);
                if !has_runs {
                    continue;
                }
                match self
                    .trash_rejected_runs(&project.name, &asset.name, now_utc, &seen)
                    .await
                {
                    Ok(trashed) => {
                        self.diagnostics().passed(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::of("trash.check_rejected_runs"),
                        );
                        report.runs_trashed.extend(trashed);
                    }
                    Err(e) => {
                        tracing::warn!(project = %project.name, asset = %asset.name, error = %e, "rejected runs of an asset weren't checked");
                        let diagnostics = self.diagnostics();
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::of("trash.check_rejected_runs"),
                            &format!("An asset's rejected candidate runs weren't checked for the trash; the next upkeep tries again: {e}"),
                            json!({"project": project.name, "asset_id": asset.name}),
                        );
                    }
                }
            }
        }
        Ok(report)
    }

    /// The sign-off dates of the automatic versions whose runs' records an override replaced
    /// (`signed_off.overrides_auto_pick`, P4b-R38), read from each version's snapshot in the
    /// asset folder `asset`: (version, date). A version whose snapshot can't be read has none.
    async fn overridden_dates(&self, asset: &WsPath, view: &ManifestView) -> Vec<(Version, i64)> {
        let mut dates = Vec::new();
        let overridden = view
            .candidate_runs
            .iter()
            .filter_map(|r| r.signed_off.as_ref()?.overrides_auto_pick.as_ref())
            .map(|o| o.version);
        for version in overridden {
            let Ok(rel) = asset.join(&format!("v{version}/{SNAPSHOT}")) else {
                continue;
            };
            let Ok(Some(bytes)) = self.read(&rel).await else {
                continue;
            };
            let date = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| Manifest::parse(t).ok())
                .and_then(|(m, _)| {
                    m.view()
                        .candidate_runs
                        .into_iter()
                        .filter_map(|r| r.signed_off)
                        .find(|s| s.version == version)
                })
                .and_then(|s| parse_date(&s.date));
            if let Some(date) = date {
                dates.push((version, date));
            }
        }
        dates
    }

    /// Moves the due rejected runs of one asset to the trash, records their `trashed_utc` and
    /// drops their region notes (in the same manifest edit), under the asset's version lock,
    /// taken only when a run is due (a first read without it decides). A due run whose folder
    /// is already in the trash (`in_trash` has an entry from that folder: the manifest edit
    /// failed, or the core stopped, after the move) only gets its `trashed_utc`, the entry's
    /// `moved_utc`.
    async fn trash_rejected_runs(
        &self,
        project: &str,
        asset_id: &str,
        now_utc: i64,
        in_trash: &[TrashRecord],
    ) -> Result<Vec<WsPath>, StoreError> {
        let asset = WsPath::parse(&format!("projects/{project}/assets/{asset_id}"))?;
        let manifest_rel = asset.join(&format!("{asset_id}.manifest.json"))?;
        let read_view = || async {
            let Some(bytes) = self.read(&manifest_rel).await? else {
                return Ok::<_, StoreError>(None);
            };
            Ok(std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| Manifest::parse(t).ok())
                .map(|(m, _)| m.view()))
        };
        let wanted = |view: &ManifestView, overridden: &[(Version, i64)], run: &CandidateRun| {
            let due = signoff_date(view, run, overridden).map(|d| d + REJECTED_KEEP_DAYS * DAY);
            run.status.as_deref() == Some("rejected")
                && !run.pinned
                && run.trashed_utc.is_none()
                && due.is_some_and(|due| now_utc >= due)
        };
        // The version lock only when a run is due: a pass over an asset with nothing to move
        // never holds it, so it never looks like a sign-off to `asset.trash`'s in-use check
        // (CORE-157). The manifest is read again under the lock.
        let Some(first) = read_view().await? else {
            return Ok(Vec::new());
        };
        let overridden = self.overridden_dates(&asset, &first).await;
        if !first
            .candidate_runs
            .iter()
            .any(|r| wanted(&first, &overridden, r))
        {
            return Ok(Vec::new());
        }
        let _guard = self.version_lock(project, asset_id).lock_owned().await;
        let Some(view) = read_view().await? else {
            return Ok(Vec::new());
        };
        let overridden = self.overridden_dates(&asset, &view).await;
        let mut trashed = Vec::new();
        for run in &view.candidate_runs {
            if !wanted(&view, &overridden, run) {
                continue;
            }
            let folder = asset.join(&format!("candidates/{}", run.run_id))?;
            let abs = folder.abs(self.root());
            let present = blocking(move || Ok(lil_platform::fs::attributes(&abs).is_ok()))
                .await
                .unwrap_or(false);
            let stamp = if present {
                let locked = match self.check_locks(&folder).await {
                    Ok(()) => self.refuse_locks_within(&folder, &folder).await,
                    Err(e) => Err(e),
                };
                match locked {
                    Ok(()) => self
                        .diagnostics()
                        .passed(&codes::CORE_UPKEEP_FAILED, Op::of("trash.check_run_locks")),
                    // A lock in the manifest keeps the run where it is: what the lock is for.
                    Err(StoreError::Locked(_)) => {
                        tracing::info!(run = %folder, "a locked rejected run stays");
                        continue;
                    }
                    Err(e) => {
                        tracing::warn!(run = %folder, error = %e, "a rejected run's locks couldn't be checked; it stays");
                        let diagnostics = self.diagnostics();
                        diagnostics.report(
                            &codes::CORE_UPKEEP_FAILED,
                            Op::of("trash.check_run_locks"),
                            &format!("A rejected candidate run's locks couldn't be checked, so it stays out of the trash for now: {e}"),
                            json!({"run": folder.as_str()}),
                        );
                        continue;
                    }
                }
                self.trash_now(&folder, "rejected candidates, 90 days after sign-off")
                    .await?;
                tracing::info!(run = %folder, "a rejected run went to the trash");
                trashed.push(folder.clone());
                lil_schema::time::rfc3339(now_utc)
            } else {
                let key = path_key(folder.as_str());
                let Some(entry) = in_trash.iter().find(|r| path_key(&r.original_path) == key)
                else {
                    continue;
                };
                tracing::info!(run = %folder, entry = %entry.entry_id, "a rejected run already in the trash gets its trashed_utc");
                entry.moved_utc.clone()
            };
            let id = run.run_id.clone();
            self.edit_manifest(
                &manifest_rel,
                &|m: &mut Manifest| {
                    for entry in m.runs_mut() {
                        let this = entry.get("run_id").and_then(Value::as_str) == Some(id.as_str());
                        // A non-string `trashed_utc` reads as not trashed (`is_open`'s rule):
                        // the run takes the stamp, so it reads as trashed once moved.
                        if this && entry.get("trashed_utc").and_then(Value::as_str).is_none() {
                            entry.insert("trashed_utc".to_string(), Value::from(stamp.as_str()));
                        }
                    }
                    // The run's region notes go with its files (CORE-180; Appendix J), with no
                    // event: they no longer counted.
                    lil_schema::notes::drop_run_notes(m, &id);
                    Ok(())
                },
                Writer::Other,
            )
            .await?;
        }
        Ok(trashed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: ARCH-058
    fn dates_parse_as_utc() {
        assert_eq!(parse_date("1970-01-01"), Some(0));
        assert_eq!(parse_date("2027-01-15"), Some(1_799_971_200));
        assert_eq!(parse_date("2028-02-29"), Some(1_835_395_200));
        assert_eq!(parse_date("2027-02-29"), None);
        assert_eq!(parse_date("2027-13-01"), None);
        assert_eq!(parse_date("27-01-15"), None);
        assert_eq!(parse_rfc3339("2027-01-15T08:00:00Z"), Some(1_800_000_000));
        assert_eq!(
            parse_rfc3339("2027-01-15T08:00:00.250Z"),
            Some(1_800_000_000)
        );
        for bad in [
            "2027-01-15T08:00:00",
            "2027-01-15 08:00:00Z",
            "2027-01-15T24:00:00Z",
            "2027-01-15T08:00:00+01:00",
            "2027-01-15T08:00:00.Z",
        ] {
            assert_eq!(parse_rfc3339(bad), None, "{bad}");
        }
        for (unix, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (1_800_000_000, "2027-01-15T08:00:00Z"),
            (1_835_438_400, "2028-02-29T12:00:00Z"),
        ] {
            assert_eq!(lil_schema::time::rfc3339(unix), text);
            assert_eq!(parse_rfc3339(text), Some(unix));
        }
    }

    #[test] // spec: ARCH-058
    fn entry_ids_are_te_and_16_hex() {
        assert!(is_entry_id("te_0123456789abcdef"));
        assert!(!is_entry_id("te_0123456789abcde"));
        assert!(!is_entry_id("sh_0123456789abcdef"));
        assert!(!is_entry_id("te_0123456789abcdeg"));
        assert!(!is_entry_id("../te_0123456789abcdef"));
    }

    #[test] // spec: CORE-032
    fn a_rejected_run_counts_from_the_sign_off_that_rejected_it() {
        let text = serde_json::json!({
            "asset_id": "a", "project": "p",
            "candidate_runs": [
                {"run_id": "r_1", "status": "selected", "created": "2026-10-01T00:00:00Z",
                 "target_version": "1.0.0", "files": [],
                 "signed_off": {"by": "cli", "date": "2026-10-02", "version": "1.0.0"}},
                {"run_id": "r_2", "status": "selected", "created": "2026-10-05T00:00:00Z",
                 "target_version": "1.1.0", "files": [],
                 "signed_off": {"by": "cli", "date": "2026-11-20", "version": "2.0.0"}},
                {"run_id": "r_3", "status": "rejected", "created": "2026-10-01T00:00:00Z",
                 "target_version": "1.0.0", "rejected_at_version": "2.0.0", "files": []},
                {"run_id": "r_4", "status": "rejected", "created": "2026-10-01T00:00:00Z",
                 "target_version": "1.0.0", "files": []},
            ],
        })
        .to_string();
        let view = Manifest::parse(&text).unwrap().0.view();
        // Recorded: the sign-off of 2.0.0 rejected it, though it targeted 1.0.0.
        assert_eq!(
            signoff_date(&view, &view.candidate_runs[2], &[]),
            parse_date("2026-11-20")
        );
        // Not recorded (older manifests): the sign-off of its target version.
        assert_eq!(
            signoff_date(&view, &view.candidate_runs[3], &[]),
            parse_date("2026-10-02")
        );
    }

    #[test] // spec: CORE-026
    fn version_folders_are_recognised() {
        for yes in [
            "projects/p/assets/a/v1.0.0",
            "projects/p/assets/a/V2.1.3/x.png",
        ] {
            assert!(in_version_folder(&WsPath::parse(yes).unwrap()), "{yes}");
        }
        for no in [
            "projects/p/assets/a/candidates/v1.0.0/x.png",
            "projects/p/assets/a/v1.0/x.png",
            "notes/v1.0.0/x.png",
        ] {
            assert!(!in_version_folder(&WsPath::parse(no).unwrap()), "{no}");
        }
    }

    /// CORE-110: an entry's record goes only after its payload. The order comes from the purge's
    /// steps, never from the order the folder lists its names in: the test checks the record at
    /// the moment the payload is gone, and a stray temp that lists before `payload` goes
    /// before the record too.
    #[test] // spec: CORE-110, ARCH-058
    fn a_purge_removes_the_record_last() {
        use lil_platform::fs::{Share, SystemProbe};
        use lil_testkit::HandleHolder;
        use lil_testkit::files::write_file;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let day = root.join(TRASH_DIR).join("2027-01-01");
        let dir = day.join("te_0123456789abcdef");
        let (payload, record) = (dir.join(PAYLOAD), dir.join(RECORD));
        write_file(&record, b"{}");
        write_file(&dir.join(".a-stray-temp"), b"t");
        write_file(&payload.join("pile").join("a.txt"), b"a");
        write_file(&payload.join("pile").join("z.txt"), b"z");
        let probe = SystemProbe;

        // The last step is refused while the payload is there: the record stays.
        assert!(finish_purge(root, &probe, &dir, &day).is_err());
        assert!(record.exists() && payload.exists());

        // A held payload file stops the first step part-way; the record stays.
        let held = HandleHolder::hold(&payload.join("pile").join("z.txt"), Share::None);
        assert!(purge_payload(root, &probe, &dir, &day).is_err());
        assert!(
            payload.join("pile").join("a.txt").exists(),
            "the entry isn't whole"
        );
        assert!(
            record.exists(),
            "the record went with a part of the payload"
        );
        held.release();

        // The payload is gone and the record is still there; then the rest goes.
        purge_payload(root, &probe, &dir, &day).unwrap();
        assert!(!payload.exists());
        assert!(
            record.exists(),
            "the record went before the payload was gone"
        );
        finish_purge(root, &probe, &dir, &day).unwrap();
        assert!(!dir.exists());
        assert!(!day.exists(), "the empty day folder stays");

        // A payload already gone (a purge that stopped after its first step) is fine.
        purge_payload(root, &probe, &dir, &day).unwrap();
    }
}
