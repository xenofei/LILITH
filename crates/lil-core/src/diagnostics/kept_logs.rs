//! The log lines of the findings' incidents (QA-105, QA-120; Appendix M "Pruning"), kept as
//! long as the findings' other evidence. A process's log of a day goes once it has written 14
//! newer ones (ARCH-117). Before that, once it has written [`FRESH_DAYS`] newer ones,
//! [`Diagnostics::keep_incident_logs`] copies the day's lines within
//! [`super::bundle::INCIDENT_MARGIN`] of a pinned finding's kept occurrences to a file of the
//! same name in [`KEPT_LOGS_DIR`], beside the store.
//!
//! - It runs with the watch ([`super::watch_by_itself`]), at start and every [`PRUNE_EVERY`],
//!   but not while the clock may be wrong ([`super::store`]).
//! - A kept file goes once no pinned finding has an occurrence near its day. An empty one says
//!   the day's log had no line of the incident.
//! - What is kept counts toward [`super::store::PINNED_CAP`], after the occurrences and the
//!   incidents' events: the newest days first, and a day that doesn't fit goes whole.
//! - The lines are as private as the logs, which are written unredacted: they leave the PC only
//!   through a bundle's redaction ([`super::bundle`]), which reads a kept file when the log
//!   itself is gone ([`incident_files`]).

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use lil_platform::Env;

use super::bundle::{incident_logs, log_files, read_near};
use super::store::PRUNE_EVERY;
use super::{Diagnostics, lock};
use crate::store::{FailPoints, fsops};

/// The folder of the kept lines, in the local folder.
pub const KEPT_LOGS_DIR: &str = "diagnostics-logs";
/// A process's newest day files, which are not copied yet: half of the 14 that are kept.
pub const FRESH_DAYS: usize = 7;

/// The log files that cover the incident at `times` (Unix ms): the logs' own day files, and
/// the kept one of each day whose log is gone; the core's first, then by name.
pub(super) fn incident_files(env: &Env, times: &[i64]) -> Vec<PathBuf> {
    let mut files = incident_logs(&env.logs_dir(), times);
    let there: HashSet<_> = files.iter().filter_map(|f| f.file_name()).collect();
    let kept: Vec<PathBuf> = incident_logs(&env.local_dir().join(KEPT_LOGS_DIR), times)
        .into_iter()
        .filter(|f| f.file_name().is_some_and(|name| !there.contains(name)))
        .collect();
    files.extend(kept);
    files.sort_by_key(|f| {
        let name = f.file_name().unwrap_or_default().to_os_string();
        (!name.to_string_lossy().starts_with("lil-core."), name)
    });
    files
}

/// The day files of `dir` that each process has written [`FRESH_DAYS`] newer ones than.
fn ageing(dir: &Path) -> HashSet<PathBuf> {
    let mut days: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (process, date) in log_files(dir) {
        days.entry(process).or_default().push(date);
    }
    let mut old = HashSet::new();
    for (process, mut dates) in days {
        dates.sort_unstable_by(|a, b| b.cmp(a));
        let past = dates.iter().skip(FRESH_DAYS);
        old.extend(past.map(|date| dir.join(format!("{process}.{date}.log"))));
    }
    old
}

/// Writes `lines` as the new file `path`.
fn keep(path: &Path, lines: &[u8]) -> std::io::Result<()> {
    let temp = "keeping.tmp";
    // An interrupted run's.
    let _ = fsops::remove_file(&path.with_file_name(temp));
    fsops::write_new_file(path, temp, lines, &FailPoints::none())
}

impl Diagnostics {
    /// [`Diagnostics::keep_incident_logs`], when [`PRUNE_EVERY`] has passed since the last.
    pub(super) fn keep_logs_by_the_clock(&self) {
        let now = self.clock.monotonic();
        {
            let mut last = lock(&self.logs_kept);
            if last.is_some_and(|at| now.saturating_sub(at) < PRUNE_EVERY) {
                return;
            }
            *last = Some(now);
        }
        self.keep_incident_logs();
    }

    /// Keeps the incidents' log lines and drops those no longer needed (module docs). It reads
    /// files: call it on a blocking thread.
    pub fn keep_incident_logs(&self) {
        let Some((times, mut left)) = self.store.incident_evidence(self.clock.utc_now()) else {
            return;
        };
        let logs = self.env.logs_dir();
        let folder = self.env.local_dir().join(KEPT_LOGS_DIR);
        // By date, each with the log its lines are still to be read from.
        let mut wanted: BTreeMap<(String, String), Option<PathBuf>> = BTreeMap::new();
        let ageing = ageing(&logs);
        let sources = incident_logs(&logs, &times);
        for source in sources.into_iter().filter(|f| ageing.contains(f)) {
            if let Some(day) = day_of(&source) {
                wanted.insert(day, Some(source));
            }
        }
        for kept in incident_logs(&folder, &times) {
            wanted.extend(day_of(&kept).map(|day| (day, None)));
        }
        for (process, date) in log_files(&folder) {
            let path = folder.join(format!("{process}.{date}.log"));
            if !wanted.contains_key(&(date, process)) {
                let _ = fsops::remove_file(&path);
            }
        }
        let mut bytes = 0;
        for ((date, process), source) in wanted.into_iter().rev() {
            let path = folder.join(format!("{process}.{date}.log"));
            let size = match (std::fs::metadata(&path), source) {
                (Ok(meta), _) => meta.len(),
                (Err(_), None) => continue,
                (Err(_), Some(source)) => {
                    let kept = read_near(&source, &times, u64::MAX).and_then(|lines| {
                        let size = lines.len() as u64;
                        if size <= left {
                            keep(&path, &lines)?;
                        }
                        Ok(size)
                    });
                    match kept {
                        Ok(size) => size,
                        Err(e) => {
                            // Tried again at the next run; a bundle says which logs are gone.
                            tracing::info!(error = %e, "an incident's log lines can't be kept");
                            continue;
                        }
                    }
                }
            };
            if size > left {
                let _ = fsops::remove_file(&path);
            } else {
                left -= size;
                bytes += size;
            }
        }
        self.store.set_kept_logs(bytes);
    }
}

/// The date and process of a log's path.
fn day_of(path: &Path) -> Option<(String, String)> {
    let (process, date) = super::bundle::log_name(path.file_name()?.to_str()?)?;
    Some((date.to_string(), process.to_string()))
}
