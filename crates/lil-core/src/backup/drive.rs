//! Drive destinations by identity (OPS-051, OPS-061, OPS-062; Appendix L "Marker file" and
//! "Drives that could be a destination").
//!
//! The volumes come in as a list ([`lil_platform::volume::volumes`] in production), so every
//! rule here is tested with injected volumes and fixture folders: no test needs a second drive.

use std::path::{Component, Path, PathBuf};

use lil_platform::fs::SyncProvider;
use lil_platform::volume::Volume;
use serde::{Deserialize, Serialize};

/// The marker file's name, in the repository folder (Appendix L "Marker file").
pub const MARKER_FILE: &str = ".lilith-destination.json";

/// The folder on a drive that holds its repositories (`<root>\LILITH-Backups\<repo_id>`).
pub const BACKUPS_FOLDER: &str = "LILITH-Backups";

/// A marker file is a few dozen bytes; anything past this isn't one.
const MARKER_MAX_BYTES: u64 = 64 * 1024;

/// The marker file: written once after `init`, never rewritten (Appendix L).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// The id of the destination that made the repository (`dst_…`).
    pub id: String,
    /// restic's repository id.
    pub repo_id: String,
    /// When it was written, RFC 3339 in UTC.
    pub created: String,
}

/// What finds a drive destination: the fields of its record that name its identity
/// (Appendix L "Destination record"). No drive letter is among them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveRecord {
    /// The drive's volume GUID, `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`.
    pub volume_guid: String,
    /// The `id` its marker file holds.
    pub marker: String,
    /// restic's repository id.
    pub repo_id: String,
    /// The repository folder, relative to the volume's root: `LILITH-Backups\<repo_id>`.
    pub path: String,
}

/// Where a drive destination is now (Appendix L "Marker file").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// Its volume is mounted and the marker there is its own: the repository folder at the
    /// volume's current mount path, for this run only.
    Here(PathBuf),
    /// Its volume isn't mounted, or holds no marker at its path.
    Absent,
    /// A marker there holds another id or repository id, or its marker is on a volume with
    /// another GUID (a copied folder). Nothing is ever written to it.
    Imposter,
}

/// What the marker file in a folder says.
enum Read {
    /// There is no marker file (or it can't be reached).
    Missing,
    /// A marker that parses.
    Holds(Marker),
    /// A file is there that isn't a marker this code wrote.
    Unreadable,
}

/// `path` when it is a plain relative folder: no drive, root, `.` or `..` part, so joined to
/// a volume's root it never leads off the volume.
fn plain_relative(path: &str) -> Option<&Path> {
    let rel = Path::new(path);
    let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
    (plain && rel.components().next().is_some()).then_some(rel)
}

fn read_marker(folder: &Path) -> Read {
    let file = folder.join(MARKER_FILE);
    match std::fs::metadata(&file) {
        Err(_) => return Read::Missing,
        Ok(meta) if !meta.is_file() || meta.len() > MARKER_MAX_BYTES => return Read::Unreadable,
        Ok(_) => {}
    }
    match std::fs::read(&file) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_or(Read::Unreadable, Read::Holds),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Missing,
        Err(_) => Read::Unreadable,
    }
}

/// Finds the drive destination `record` among the mounted `volumes`, by identity only
/// (OPS-051): the volume with its GUID, and the marker at its path there.
/// - [`Found::Here`] when that volume is mounted and its marker holds the record's `marker`
///   and `repo_id`, whatever other volumes hold;
/// - else [`Found::Imposter`] when that volume's marker holds another id or repository id, or
///   isn't a marker at all, or when another volume holds, at the record's path, a marker with
///   the record's `marker` or `repo_id` (a copied folder);
/// - else [`Found::Absent`]. A record whose `path` isn't a plain relative folder finds nothing.
pub fn find(record: &DriveRecord, volumes: &[Volume]) -> Found {
    let ours = |m: &Marker| m.id == record.marker && m.repo_id == record.repo_id;
    let copied = |m: &Marker| m.id == record.marker || m.repo_id == record.repo_id;
    // A path that isn't a plain relative folder finds nothing on any volume.
    let Some(rel) = plain_relative(&record.path) else {
        return Found::Absent;
    };
    let mut imposter = false;
    for v in volumes {
        let folder = v.root.join(rel);
        let read = read_marker(&folder);
        if v.guid.eq_ignore_ascii_case(&record.volume_guid) {
            match read {
                Read::Holds(m) if ours(&m) => return Found::Here(folder),
                Read::Holds(_) | Read::Unreadable => imposter = true,
                Read::Missing => {}
            }
        } else if matches!(&read, Read::Holds(m) if copied(m)) {
            imposter = true;
        }
    }
    if imposter {
        Found::Imposter
    } else {
        Found::Absent
    }
}

/// Whether `record`, `found` so among the mounted `volumes`, is merely away: absent, and no volume
/// with its GUID is mounted. A drive that is plugged in but whose folder or marker is gone, and an
/// imposter, are faults (Appendix L "Marker file").
pub fn away(record: &DriveRecord, found: &Found, volumes: &[Volume]) -> bool {
    *found == Found::Absent && !connected(record, volumes)
}

/// Whether the drive of `record`, `found` so among the mounted `volumes`, is plugged in without its
/// backups: its folder or marker is gone, or another's. A copy on another volume while the drive
/// itself is unplugged is none of this (Appendix L "Marker file").
pub fn backups_missing(record: &DriveRecord, found: &Found, volumes: &[Volume]) -> bool {
    !matches!(found, Found::Here(_)) && connected(record, volumes)
}

/// Why a drive's backups can't be reached (`backup.destination_missing`), as one look at the
/// mounted volumes shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// The drive is merely away ([`away`]).
    Away,
    /// It isn't connected, but a copy of it is on another volume.
    Copied,
    /// It is connected, and no backup is on it: [`backups_missing`], or no file of one is left.
    NoBackups,
    /// Its folder and marker are there, and files of backups, or files that can't be read.
    Unopened,
}

/// Why the backups of `record`, `found` so among the mounted `volumes`, can't be reached. One that
/// is found is asked about only when restic finds no repository there (its exit code 10).
pub fn missing(record: &DriveRecord, found: &Found, volumes: &[Volume]) -> Missing {
    match found {
        Found::Here(repo) => match snapshot_files(repo) {
            SnapshotFiles::NoRepository | SnapshotFiles::None => Missing::NoBackups,
            SnapshotFiles::Some | SnapshotFiles::Unreadable => Missing::Unopened,
        },
        _ if backups_missing(record, found, volumes) => Missing::NoBackups,
        _ if away(record, found, volumes) => Missing::Away,
        _ => Missing::Copied,
    }
}

/// Whether a mounted volume has `record`'s GUID, whatever is on it.
pub fn connected(record: &DriveRecord, volumes: &[Volume]) -> bool {
    volumes
        .iter()
        .any(|v| v.guid.eq_ignore_ascii_case(&record.volume_guid))
}

/// What a repository's `snapshots` folder holds ([`snapshot_files`]).
pub enum SnapshotFiles {
    /// There is no repository folder.
    NoRepository,
    /// No file (or no `snapshots` folder).
    None,
    /// A file at least: a backup.
    Some,
    /// The folder couldn't be read.
    Unreadable,
}

/// What the `snapshots` folder of the repository folder `repo` holds: each file there is one
/// backup, and none needs the password to be seen.
pub fn snapshot_files(repo: &Path) -> SnapshotFiles {
    use std::io::ErrorKind::NotFound;
    match std::fs::metadata(lil_platform::fs::long_path(repo)) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return SnapshotFiles::NoRepository,
        Err(e) if e.kind() == NotFound => return SnapshotFiles::NoRepository,
        Err(_) => return SnapshotFiles::Unreadable,
    }
    let mut entries = match std::fs::read_dir(lil_platform::fs::long_path(&repo.join("snapshots")))
    {
        Ok(entries) => entries,
        Err(e) if e.kind() == NotFound => return SnapshotFiles::None,
        Err(_) => return SnapshotFiles::Unreadable,
    };
    match entries.next() {
        None => SnapshotFiles::None,
        Some(Ok(_)) => SnapshotFiles::Some,
        Some(Err(_)) => SnapshotFiles::Unreadable,
    }
}

/// [`repositories`] of `volume`, or none when it can't hold backups
/// ([`WhyNot::NotFixedOrRemovable`]: a network, optical or RAM drive, never read for them): the
/// one read both `backup.destinations`' `has_backups` and `lil backup reconnect`'s offer use.
pub fn repositories_on(volume: &Volume) -> Vec<Marker> {
    if !volume.fixed {
        return Vec::new();
    }
    repositories(&volume.root)
}

/// The repositories in the `LILITH-Backups` folder of the volume mounted at `root`: each
/// folder there whose marker parses and names that folder as its repository
/// (`LILITH-Backups\<repo_id>`, Appendix L "Marker file"), newest `created` first. A folder
/// that can't be read lists nothing. Read only: nothing on the drive is changed.
pub fn repositories(root: &Path) -> Vec<Marker> {
    let Ok(entries) = std::fs::read_dir(lil_platform::fs::long_path(&root.join(BACKUPS_FOLDER)))
    else {
        return Vec::new();
    };
    let mut found: Vec<Marker> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            let name = e.file_name().to_str()?.to_string();
            match read_marker(&root.join(BACKUPS_FOLDER).join(&name)) {
                Read::Holds(m) if m.repo_id == name => Some(m),
                _ => None,
            }
        })
        .collect();
    found.sort_by(|a, b| b.created.cmp(&a.created).then(a.repo_id.cmp(&b.repo_id)));
    found
}

/// Why a volume can't hold backups (Appendix L "Drives that could be a destination").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhyNot {
    /// A network, optical or RAM drive.
    NotFixedOrRemovable,
    /// On a physical disk that also holds what it would protect.
    SameDisk,
    /// Its root or its `LILITH-Backups` folder is inside a synced folder (OPS-061, OPS-062).
    Synced(SyncProvider),
    /// Less free space than the files a backup would read now.
    NoRoom,
}

impl WhyNot {
    /// The `why_not` code `backup.destinations` answers with.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFixedOrRemovable => "not_fixed_or_removable",
            Self::SameDisk => "same_disk",
            Self::Synced(_) => "synced",
            Self::NoRoom => "no_room",
        }
    }
}

/// Where the protected folder lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Location {
    /// On a disk of this PC.
    Local,
    /// On a network share (`lil_platform::fs::volume_info`'s `remote`): no disk of this PC holds
    /// it, so any local disk can hold its backups.
    Remote,
}

/// What a backup drive must not share, and must have room for.
///
/// Same disk (Review Focus 2): a candidate is refused when one of its disks is one of
/// `disks`. A [`Location::Local`] folder whose `disks` Windows can't name refuses every
/// candidate, since none can be shown to be on another disk; a [`Location::Remote`] one is on no
/// local disk, so its empty `disks` refuse none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protected {
    /// Where the workspace folder lies, or, with no workspace open, the local data folder.
    pub location: Location,
    /// The physical disks of that folder ([`lil_platform::volume::disks_of`]).
    pub disks: Vec<u32>,
    /// The bytes a backup would read now: the workspace folder, the settings and the local
    /// data items.
    pub needed_bytes: u64,
}

/// A mounted volume that holds no destination yet, and why it can't hold backups (`None`: it
/// can).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub volume: Volume,
    pub why_not: Option<WhyNot>,
}

/// The drives that could become a destination: every volume of `volumes` that holds no
/// destination of `destinations` yet (by GUID), in the order given, each with the first reason
/// that applies, in this order (Appendix L):
/// - [`WhyNot::NotFixedOrRemovable`]: not a fixed or removable drive;
/// - [`WhyNot::SameDisk`]: one of its disks is one of `protected`'s (a second partition, or one
///   extent of a volume that spans disks, is enough), or Windows names no disk for it, or for
///   a local `protected` folder, since it then can't be shown to be another disk (see
///   [`Protected`]);
/// - [`WhyNot::Synced`]: `synced_by` names a program for its root or its `LILITH-Backups`
///   folder. In production the sync programs' settings are read once per listing:
///   `let sources = SyncSources::read();` then `|p| synced_by_in(p, &sources)`
///   (`lil_platform::fs`);
/// - [`WhyNot::NoRoom`]: less free space than `protected.needed_bytes`.
pub fn candidates(
    protected: &Protected,
    destinations: &[DriveRecord],
    volumes: &[Volume],
    synced_by: impl Fn(&Path) -> Option<SyncProvider>,
) -> Vec<Candidate> {
    volumes
        .iter()
        .filter(|v| {
            !destinations
                .iter()
                .any(|d| d.volume_guid.eq_ignore_ascii_case(&v.guid))
        })
        .map(|v| Candidate {
            volume: v.clone(),
            why_not: why_not(protected, v, &synced_by),
        })
        .collect()
}

/// Whether the volume `v` can't be shown to be on another physical disk than `protected`'s
/// folder ([`WhyNot::SameDisk`]): one of its disks is one of `protected`'s, or Windows names no
/// disk for it, or for a local `protected` folder (see [`Protected`]). A run checks it too,
/// before restic runs (Appendix L "restic's exit codes").
pub fn same_disk(protected: &Protected, v: &Volume) -> bool {
    let unknown =
        v.disks.is_empty() || (protected.location == Location::Local && protected.disks.is_empty());
    unknown || v.disks.iter().any(|d| protected.disks.contains(d))
}

fn why_not(
    protected: &Protected,
    v: &Volume,
    synced_by: &impl Fn(&Path) -> Option<SyncProvider>,
) -> Option<WhyNot> {
    if !v.fixed {
        return Some(WhyNot::NotFixedOrRemovable);
    }
    if same_disk(protected, v) {
        return Some(WhyNot::SameDisk);
    }
    if let Some(provider) = synced_by(&v.root).or_else(|| synced_by(&v.root.join(BACKUPS_FOLDER))) {
        return Some(WhyNot::Synced(provider));
    }
    if v.free_bytes < protected.needed_bytes {
        return Some(WhyNot::NoRoom);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::fsops::{ensure_dir, write_file_atomic};

    const GUID_A: &str = "{aaaaaaaa-0000-0000-0000-000000000001}";
    const GUID_B: &str = "{bbbbbbbb-0000-0000-0000-000000000002}";
    const GUID_C: &str = "{cccccccc-0000-0000-0000-000000000003}";

    fn volume(guid: &str, root: &Path, disks: &[u32]) -> Volume {
        Volume {
            guid: guid.to_string(),
            root: root.to_path_buf(),
            label: String::new(),
            disks: disks.to_vec(),
            fixed: true,
            free_bytes: 1 << 40,
        }
    }

    fn record() -> DriveRecord {
        DriveRecord {
            volume_guid: GUID_A.to_string(),
            marker: "dst_0a1b2c3d".to_string(),
            repo_id: "5f1e".to_string(),
            path: r"LILITH-Backups\5f1e".to_string(),
        }
    }

    /// Writes the marker `{id, repo_id, created}` at the record's path under `root`.
    fn put_marker(root: &Path, id: &str, repo_id: &str) -> PathBuf {
        let folder = root.join("LILITH-Backups").join("5f1e");
        ensure_dir(&folder).unwrap();
        let marker = Marker {
            id: id.to_string(),
            repo_id: repo_id.to_string(),
            created: "2026-12-19T10:00:00Z".to_string(),
        };
        write_file_atomic(
            &folder.join(MARKER_FILE),
            &serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
        folder
    }

    /// Two fake volume roots, as two drives would be mounted.
    fn roots() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let one = dir.path().join("one");
        let two = dir.path().join("two");
        ensure_dir(&one).unwrap();
        ensure_dir(&two).unwrap();
        (dir, one, two)
    }

    /// Every repository folder whose marker names it, newest first; a folder without a marker,
    /// or whose marker names another folder, is not one.
    #[test] // spec: OPS-051, OPS-103
    fn a_volumes_repositories_are_those_whose_marker_names_their_folder() {
        let (_dir, root, _) = roots();
        assert!(repositories(&root).is_empty());
        let put = |folder: &str, repo_id: &str, created: &str| {
            let at = root.join(BACKUPS_FOLDER).join(folder);
            ensure_dir(&at).unwrap();
            let m = Marker {
                id: "dst_0a1b2c3d".into(),
                repo_id: repo_id.into(),
                created: created.into(),
            };
            write_file_atomic(&at.join(MARKER_FILE), &serde_json::to_vec(&m).unwrap()).unwrap();
        };
        put("aaaa", "aaaa", "2026-11-01T10:00:00Z");
        put("bbbb", "bbbb", "2026-12-01T10:00:00Z");
        put("cccc", "dddd", "2026-12-05T10:00:00Z");
        ensure_dir(&root.join(BACKUPS_FOLDER).join("empty")).unwrap();
        let found: Vec<String> = repositories(&root).into_iter().map(|m| m.repo_id).collect();
        assert_eq!(found, ["bbbb", "aaaa"]);
    }

    #[test] // spec: OPS-051
    fn the_marker_file_has_appendix_l_fields() {
        let m = Marker {
            id: "dst_0a1b2c3d".into(),
            repo_id: "r".into(),
            created: "2026-12-19T10:00:00Z".into(),
        };
        assert_eq!(
            serde_json::to_value(&m).unwrap(),
            serde_json::json!({"id": "dst_0a1b2c3d", "repo_id": "r", "created": "2026-12-19T10:00:00Z"})
        );
        assert_eq!(MARKER_FILE, ".lilith-destination.json");
    }

    /// The record's volume with its marker is here, wherever it is mounted now: the letter it
    /// had when it was added is never looked at.
    #[test] // spec: OPS-051
    fn a_drive_whose_letter_changed_is_found_by_its_guid() {
        let (_dir, one, two) = roots();
        let folder = put_marker(&two, "dst_0a1b2c3d", "5f1e");
        // The drive was elsewhere when it was added; now GUID_A is mounted at `two`, and
        // another drive (GUID_B, no marker) got the old place.
        let vols = [volume(GUID_B, &one, &[1]), volume(GUID_A, &two, &[2])];
        assert_eq!(find(&record(), &vols), Found::Here(folder));
    }

    /// GUIDs compare without regard to case.
    #[test] // spec: OPS-051
    fn the_guid_compares_without_case() {
        let (_dir, one, _two) = roots();
        let folder = put_marker(&one, "dst_0a1b2c3d", "5f1e");
        let vols = [volume(&GUID_A.to_uppercase(), &one, &[1])];
        assert_eq!(find(&record(), &vols), Found::Here(folder));
    }

    /// A different drive that got the old letter, with no marker, finds nothing: absent.
    #[test] // spec: OPS-051
    fn no_marker_is_absent() {
        let (_dir, one, two) = roots();
        // The record's volume is mounted but its repository folder is gone.
        let vols = [volume(GUID_A, &one, &[1]), volume(GUID_B, &two, &[2])];
        assert_eq!(find(&record(), &vols), Found::Absent);
        // The record's volume isn't mounted at all.
        let vols = [volume(GUID_B, &two, &[2])];
        assert_eq!(find(&record(), &vols), Found::Absent);
        assert_eq!(find(&record(), &[]), Found::Absent);
    }

    /// The record's marker copied to another drive: the GUID disagrees, so it is an imposter,
    /// and nothing is written to it.
    #[test] // spec: OPS-051
    fn the_marker_under_another_guid_is_an_imposter() {
        let (_dir, one, two) = roots();
        put_marker(&two, "dst_0a1b2c3d", "5f1e");
        let vols = [volume(GUID_B, &two, &[2])];
        assert_eq!(find(&record(), &vols), Found::Imposter);
        // The record's own volume is mounted too, without the marker: still an imposter.
        let vols = [volume(GUID_A, &one, &[1]), volume(GUID_B, &two, &[2])];
        assert_eq!(find(&record(), &vols), Found::Imposter);
        // With the real drive here as well, the real one is found and the copy ignored.
        let folder = put_marker(&one, "dst_0a1b2c3d", "5f1e");
        assert_eq!(find(&record(), &vols), Found::Here(folder));
    }

    /// The record's volume holds another destination's marker, or another repository's, or a
    /// marker that can't be read: an imposter.
    #[test] // spec: OPS-051
    fn a_marker_that_disagrees_is_an_imposter() {
        let (_dir, one, _two) = roots();
        let vols = [volume(GUID_A, &one, &[1])];
        put_marker(&one, "dst_ffffffff", "5f1e");
        assert_eq!(find(&record(), &vols), Found::Imposter);
        put_marker(&one, "dst_0a1b2c3d", "other");
        assert_eq!(find(&record(), &vols), Found::Imposter);
        let folder = put_marker(&one, "dst_0a1b2c3d", "5f1e");
        write_file_atomic(&folder.join(MARKER_FILE), b"{ not json").unwrap();
        assert_eq!(find(&record(), &vols), Found::Imposter);
    }

    /// A record whose path isn't a plain relative folder never reads outside the volume.
    #[test] // spec: OPS-051
    fn a_path_that_leaves_the_volume_finds_nothing() {
        let (_dir, one, two) = roots();
        put_marker(&two, "dst_0a1b2c3d", "5f1e");
        let vols = [volume(GUID_A, &one, &[1])];
        for path in [
            r"..\two\LILITH-Backups\5f1e".to_string(),
            two.join("LILITH-Backups")
                .join("5f1e")
                .display()
                .to_string(),
            String::new(),
        ] {
            let r = DriveRecord {
                path: path.clone(),
                ..record()
            };
            assert_eq!(find(&r, &vols), Found::Absent, "{path}");
        }
    }

    fn protected(disks: &[u32]) -> Protected {
        Protected {
            location: Location::Local,
            disks: disks.to_vec(),
            needed_bytes: 1000,
        }
    }

    fn not_synced(_: &Path) -> Option<SyncProvider> {
        None
    }

    fn why(c: &[Candidate]) -> Vec<(String, Option<WhyNot>)> {
        c.iter()
            .map(|c| (c.volume.guid.clone(), c.why_not.clone()))
            .collect()
    }

    /// A second partition of the workspace's disk is the same disk, whatever its GUID and
    /// letter; a volume that spans disks is the same disk when any of them is.
    #[test] // spec: OPS-051
    fn the_same_disk_number_is_refused() {
        let (_dir, one, two) = roots();
        let three = one.join("mounted");
        let vols = [
            volume(GUID_A, &one, &[0]),
            volume(GUID_B, &two, &[1]),
            volume(GUID_C, &three, &[2, 0]),
        ];
        let got = candidates(&protected(&[0]), &[], &vols, not_synced);
        assert_eq!(
            why(&got),
            [
                (GUID_A.to_string(), Some(WhyNot::SameDisk)),
                (GUID_B.to_string(), None),
                (GUID_C.to_string(), Some(WhyNot::SameDisk)),
            ]
        );
        // The workspace itself spans disks 1 and 3: disk 1 is refused too.
        let got = candidates(&protected(&[3, 1]), &[], &vols, not_synced);
        assert_eq!(got[1].why_not, Some(WhyNot::SameDisk));
        assert_eq!(got[0].why_not, None);
    }

    /// A fixed or removable volume whose disk Windows can't name can't be shown to be another
    /// disk, so it is refused as the same disk.
    #[test] // spec: OPS-051
    fn a_volume_with_no_known_disk_is_refused_as_the_same_disk() {
        let (_dir, one, _two) = roots();
        let vols = [volume(GUID_A, &one, &[])];
        let got = candidates(&protected(&[0]), &[], &vols, not_synced);
        assert_eq!(got[0].why_not, Some(WhyNot::SameDisk));
        let got = candidates(&protected(&[]), &[], &vols, not_synced);
        assert_eq!(got[0].why_not, Some(WhyNot::SameDisk));
    }

    /// A local workspace whose disks can't be read refuses every candidate as the same disk;
    /// one on a network share is on no local disk, so a candidate with a known disk is allowed.
    #[test] // spec: OPS-051
    fn unknown_workspace_disks_refuse_only_when_the_workspace_is_local() {
        let (_dir, one, _two) = roots();
        let vols = [volume(GUID_A, &one, &[1])];
        let got = candidates(&protected(&[]), &[], &vols, not_synced);
        assert_eq!(got[0].why_not, Some(WhyNot::SameDisk));
        let remote = Protected {
            location: Location::Remote,
            ..protected(&[])
        };
        let got = candidates(&remote, &[], &vols, not_synced);
        assert_eq!(got[0].why_not, None);
        // A candidate whose own disk is unknown is still refused.
        let vols = [volume(GUID_A, &one, &[])];
        let got = candidates(&remote, &[], &vols, not_synced);
        assert_eq!(got[0].why_not, Some(WhyNot::SameDisk));
    }

    /// `why_not` is the first that applies, in Appendix L's order; a volume that already
    /// holds a destination isn't a candidate.
    #[test] // spec: OPS-051, OPS-061, OPS-062
    fn each_reason_and_their_order() {
        let (_dir, one, two) = roots();
        let mut optical = volume(GUID_A, &one, &[]);
        optical.fixed = false;
        let mut small = volume(GUID_B, &two, &[5]);
        small.free_bytes = 999;
        let synced_root = one.join("synced");
        let synced = volume(GUID_C, &synced_root, &[0]);
        let got = candidates(
            &protected(&[9]),
            &[],
            &[optical.clone(), small.clone()],
            not_synced,
        );
        assert_eq!(got[0].why_not, Some(WhyNot::NotFixedOrRemovable));
        assert_eq!(got[1].why_not, Some(WhyNot::NoRoom));
        // Same disk comes before synced; synced before no room.
        let sync_everything = |_: &Path| Some(SyncProvider::Dropbox);
        let got = candidates(
            &protected(&[0]),
            &[],
            std::slice::from_ref(&synced),
            sync_everything,
        );
        assert_eq!(got[0].why_not, Some(WhyNot::SameDisk));
        let got = candidates(&protected(&[9]), &[], &[small.clone()], sync_everything);
        assert_eq!(got[0].why_not, Some(WhyNot::Synced(SyncProvider::Dropbox)));
        // A volume that holds a destination already is left out.
        let taken = DriveRecord {
            volume_guid: GUID_B.to_uppercase(),
            ..record()
        };
        let got = candidates(&protected(&[9]), &[taken], &[optical, small], not_synced);
        assert_eq!(
            why(&got),
            [(GUID_A.to_string(), Some(WhyNot::NotFixedOrRemovable))]
        );
    }

    /// The volume's root and its `LILITH-Backups` folder are both checked for a sync program.
    #[test] // spec: OPS-061, OPS-062
    fn synced_root_or_backups_folder_is_refused() {
        let (_dir, one, two) = roots();
        let vols = [volume(GUID_A, &one, &[1]), volume(GUID_B, &two, &[2])];
        let backups_of_two = two.join(BACKUPS_FOLDER);
        let by = |p: &Path| {
            if p == one {
                Some(SyncProvider::OneDrive)
            } else if p == backups_of_two {
                Some(SyncProvider::CloudFiles("Box".into()))
            } else {
                None
            }
        };
        let got = candidates(&protected(&[0]), &[], &vols, by);
        assert_eq!(got[0].why_not, Some(WhyNot::Synced(SyncProvider::OneDrive)));
        assert_eq!(
            got[1].why_not,
            Some(WhyNot::Synced(SyncProvider::CloudFiles("Box".into())))
        );
    }

    /// The codes `backup.destinations` answers with.
    #[test] // spec: OPS-051
    fn why_not_codes() {
        assert_eq!(WhyNot::SameDisk.code(), "same_disk");
        assert_eq!(WhyNot::Synced(SyncProvider::Other).code(), "synced");
        assert_eq!(WhyNot::NoRoom.code(), "no_room");
        assert_eq!(WhyNot::NotFixedOrRemovable.code(), "not_fixed_or_removable");
    }
}
