//! The log lines of the findings' incidents (QA-105, QA-120; Appendix M "Pruning"), kept as
//! long as the findings' other evidence. A process's log of a day goes once it has written 14
//! newer ones (ARCH-117). Before that, once it has written [`FRESH_DAYS`] newer ones,
//! [`Diagnostics::keep_incident_logs`] copies the day's lines within
//! [`super::log_files::INCIDENT_MARGIN`] of a pinned finding's kept occurrences to a file of the
//! same name in [`KEPT_LOGS_DIR`], beside the store.
//!
//! - It runs with the watch ([`super::watch_by_itself`]), at start and every [`PRUNE_EVERY`],
//!   but not while the clock may be wrong ([`super::store`]).
//! - A kept file's first line names the times it covers (`{"kept": [[from, to], …]}`, Unix ms;
//!   no log line). While the day's log is there, a day already kept is copied again when a
//!   finding, another or one that came back, needs a time it doesn't cover ([`covers`]).
//! - A kept file goes once no pinned finding has an occurrence near its day. One with no line but
//!   the first says the day's log had none of the incident.
//! - What is kept counts toward [`super::store::PINNED_CAP`], after the occurrences and the
//!   incidents' events: the newest days first, and a day that doesn't fit goes whole.
//! - The lines are as private as the logs, which are written unredacted: they leave the PC only
//!   through a bundle's redaction ([`super::bundle`]), which reads a kept file when the log
//!   itself is gone ([`incident_files`]).

use std::collections::{BTreeMap, HashSet};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};

use lil_platform::Env;
use serde_json::{Value, json};

use super::log_files::{incident_logs, log_files, log_name, read_near};
use super::store::{PRUNE_EVERY, windows};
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

/// Writes `lines` as the file `path`, in place of the one kept before.
fn keep(path: &Path, lines: &[u8]) -> std::io::Result<()> {
    let temp = "keeping.tmp";
    // An interrupted run's, and the kept file: until this is written, the day's log is there.
    let _ = fsops::remove_file(&path.with_file_name(temp));
    let _ = fsops::remove_file(path);
    fsops::write_new_file(path, temp, lines, &FailPoints::none())
}

/// Whether the kept file at `path` covers the time around each of `times` that touches its day
/// `date` (module docs).
fn covers(path: &Path, times: &[i64], date: &str) -> bool {
    let mut first = String::new();
    let _ = std::fs::File::open(path).and_then(|f| BufReader::new(f).read_line(&mut first));
    let kept: Vec<(i64, i64)> = serde_json::from_str::<Value>(&first)
        .ok()
        .and_then(|head| serde_json::from_value(head["kept"].clone()).ok())
        .unwrap_or_default();
    of_day(times, date)
        .iter()
        .all(|(from, to)| kept.iter().any(|k| k.0 <= *from && *to <= k.1))
}

/// The windows around `times` that touch the day `date`.
fn of_day(times: &[i64], date: &str) -> Vec<(i64, i64)> {
    let day = |ms: i64| lil_schema::time::date(ms.div_euclid(1000));
    let mut windows = windows(times);
    windows.retain(|(from, to)| *day(*from) <= *date && *date <= *day(*to));
    windows
}

/// Whether the core's log lines around `at` (Unix ms) are there: its log of that day, or a kept
/// one that covers it.
pub(super) fn lines_kept(env: &Env, at: i64) -> bool {
    let date = lil_schema::time::date(at.div_euclid(1000));
    let name = format!("lil-core.{date}.log");
    env.logs_dir().join(&name).exists()
        || covers(
            &env.local_dir().join(KEPT_LOGS_DIR).join(name),
            &[at],
            &date,
        )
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
            if let Some(day) = day_of(&kept) {
                wanted.entry(day).or_default();
            }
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
            let kept = std::fs::metadata(&path).map(|meta| meta.len()).ok();
            let source = source.filter(|_| kept.is_none() || !covers(&path, &times, &date));
            let size = match (kept, source) {
                (Some(size), None) => size,
                (None, None) => continue,
                (_, Some(source)) => {
                    let kept = read_near(&source, &times, u64::MAX).and_then(|near| {
                        let mut lines =
                            format!("{}\n", json!({"kept": of_day(&times, &date)})).into_bytes();
                        lines.extend(near);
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
    let (process, date) = log_name(path.file_name()?.to_str()?)?;
    Some((date.to_string(), process.to_string()))
}
