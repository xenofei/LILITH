//! The thumbnail cache's files (Appendix H "Thumbnails"; APP-038, ARCH-097): in the
//! per-workspace local data folder, `<local dir>\thumbs\<sha256[0..2]>\<sha256>.<renderer>@<version>.<px>.png`,
//! keyed by the SHA-256 of the bytes a render read (P4b-R36). A `.t<ms>` segment before
//! `.png` is reserved for a video's poster time; plan 4b writes none, and [`parse_entry`]
//! reads it. Writes go through `fsops::write_workspace_local_file`, removals through
//! `fsops::remove_workspace_local_file`.
//!
//! **The size cap** (APP-038): [`over_cap`] picks the entries that go when the cache is over its
//! cap: the least recently used first (the oldest last write: a hit touches its entry), large
//! renders (over [`LARGE_ABOVE_PX`]) before tiers.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The cache folder's name in the local data folder.
pub const THUMBS_DIR: &str = "thumbs";
/// Clean-up keeps an entry whose hash nothing live holds while it was written within this.
pub const KEEP_UNTOUCHED: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// An entry drawn above this size is a large render, which goes before the tiers when the cache
/// is over its cap (APP-038).
pub const LARGE_ABOVE_PX: u32 = 512;

/// The cache folder of the local data folder `local_dir`.
pub fn thumbs_dir(local_dir: &Path) -> PathBuf {
    local_dir.join(THUMBS_DIR)
}

/// `<sha256>.<renderer>@<version>.<px>.png`.
pub fn entry_name(sha256: &str, renderer: &str, version: u32, px: u32) -> String {
    format!("{sha256}.{renderer}@{version}.{px}.png")
}

/// The cache file of `sha256` drawn by `renderer@version` at `px`.
pub fn entry_path(
    local_dir: &Path,
    sha256: &str,
    renderer: &str,
    version: u32,
    px: u32,
) -> PathBuf {
    thumbs_dir(local_dir)
        .join(sha256.get(..2).unwrap_or_default())
        .join(entry_name(sha256, renderer, version, px))
}

/// Whether `s` is a SHA-256 in bare lowercase hex.
pub fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The SHA-256 of a cache file's name, when the name is one of the cache's:
/// `<sha256>.<renderer>@<version>.<px>[.t<ms>].png`.
pub fn parse_entry(name: &str) -> Option<&str> {
    let rest = name.strip_suffix(".png")?;
    let mut parts = rest.split('.');
    let sha = parts.next()?;
    let renderer = parts.next()?;
    let px = parts.next()?;
    let poster = parts.next();
    if parts.next().is_some() || !is_sha256(sha) {
        return None;
    }
    let (id, version) = renderer.split_once('@')?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ok = !id.is_empty()
        && id.bytes().all(|b| b.is_ascii_lowercase())
        && digits(version)
        && digits(px)
        && poster.is_none_or(|t| t.strip_prefix('t').is_some_and(digits));
    ok.then_some(sha)
}

/// One cache file found by [`list_entries`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub sha256: String,
    /// The renderer id its name holds (`image`, `icon`).
    pub renderer: String,
    /// The renderer version its name holds; `None` when it doesn't fit a `u32`.
    pub version: Option<u32>,
    /// The size in px its name holds; `None` when it doesn't fit a `u32`.
    pub px: Option<u32>,
    /// Its length in bytes.
    pub bytes: u64,
    /// Its last write.
    pub modified: SystemTime,
}

impl Entry {
    /// Whether it is a large render (over [`LARGE_ABOVE_PX`]); an entry whose size doesn't read
    /// counts as one.
    pub fn is_large(&self) -> bool {
        self.px.is_none_or(|px| px > LARGE_ABOVE_PX)
    }
}

/// The entries that go so that the rest of `entries` fit in `cap` bytes (APP-038): none when
/// they fit already; else large renders before tiers, each the least recently used (the oldest
/// last write) first, until what is left fits.
pub fn over_cap(mut entries: Vec<Entry>, cap: u64) -> Vec<Entry> {
    let mut total: u64 = entries.iter().map(|e| e.bytes).sum();
    if total <= cap {
        return Vec::new();
    }
    entries.sort_by(|a, b| {
        (!a.is_large(), a.modified, &a.path).cmp(&(!b.is_large(), b.modified, &b.path))
    });
    entries
        .into_iter()
        .take_while(|e| {
            let going = total > cap;
            total = total.saturating_sub(e.bytes);
            going
        })
        .collect()
}

/// Every cache file under `<local dir>\thumbs\<shard>\` whose name [`parse_entry`] reads and
/// whose shard is its hash's first two characters. Links are never followed, and anything
/// else (temp files, other names) is left out. The facts come from the folder listing (no
/// file is opened).
pub fn list_entries(local_dir: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let Ok(shards) = std::fs::read_dir(thumbs_dir(local_dir)) else {
        return out;
    };
    for shard in shards.flatten() {
        let is_dir = shard
            .file_type()
            .is_ok_and(|t| t.is_dir() && !t.is_symlink());
        if !is_dir {
            continue;
        }
        let shard_name = shard.file_name().to_string_lossy().into_owned();
        let Ok(files) = std::fs::read_dir(shard.path()) else {
            continue;
        };
        for file in files.flatten() {
            // From the listing; neither follows a link.
            let Ok(kind) = file.file_type() else {
                continue;
            };
            if !kind.is_file() || kind.is_symlink() {
                continue;
            }
            let Ok(meta) = file.metadata() else {
                continue;
            };
            let name = file.file_name().to_string_lossy().into_owned();
            let Some(sha) = parse_entry(&name) else {
                continue;
            };
            if sha[..2] != shard_name {
                continue;
            }
            let Ok(modified) = meta.modified() else {
                continue;
            };
            // `parse_entry` read `<sha256>.<id>@<version>.<px>`: those parts are there.
            let mut parts = name.split('.').skip(1);
            let (renderer, version) = parts
                .next()
                .and_then(|label| label.split_once('@'))
                .unwrap_or_default();
            out.push(Entry {
                path: file.path(),
                sha256: sha.to_string(),
                renderer: renderer.to_string(),
                version: version.parse().ok(),
                px: parts.next().and_then(|px| px.parse().ok()),
                bytes: meta.len(),
                modified,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, px: u32, bytes: u64, age_s: u64) -> Entry {
        Entry {
            path: PathBuf::from(name),
            sha256: "0".repeat(64),
            renderer: "image".into(),
            version: Some(2),
            px: Some(px),
            bytes,
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age_s),
        }
    }

    fn names(gone: &[Entry]) -> Vec<&str> {
        gone.iter().map(|e| e.path.to_str().unwrap()).collect()
    }

    #[test] // spec: APP-038
    fn under_the_cap_nothing_goes() {
        let all = vec![entry("a", 256, 10, 9), entry("b", 2048, 20, 99)];
        assert!(over_cap(all.clone(), 30).is_empty());
        assert!(over_cap(Vec::new(), 0).is_empty());
        assert_eq!(names(&over_cap(all, 29)), ["b"]);
    }

    #[test] // spec: APP-038
    fn large_renders_go_before_tiers_each_least_recently_used_first() {
        let all = vec![
            entry("old-tier", 256, 10, 500),
            entry("new-large", 1024, 30, 1),
            entry("old-large", 4096, 30, 100),
            entry("new-tier", 512, 10, 2),
            entry("tier-at-scale", 640, 10, 50),
        ];
        // 90 bytes in all: the large ones go first, oldest first, then the tiers.
        assert_eq!(names(&over_cap(all.clone(), 89)), ["old-large"]);
        assert_eq!(
            names(&over_cap(all.clone(), 30)),
            ["old-large", "tier-at-scale", "new-large"]
        );
        assert_eq!(
            names(&over_cap(all.clone(), 10)),
            ["old-large", "tier-at-scale", "new-large", "old-tier"]
        );
        assert_eq!(over_cap(all, 0).len(), 5);
    }

    #[test] // spec: APP-038
    fn an_entry_is_read_with_its_size_and_length() {
        let dir = tempfile::tempdir().unwrap();
        let sha = "ab".repeat(32);
        let path = entry_path(dir.path(), &sha, "image", 2, 1024);
        lil_testkit::files::write_file(&path, &[0u8; 7]);
        let found = list_entries(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].px, found[0].bytes), (Some(1024), 7));
        assert!(found[0].is_large());
    }
}
