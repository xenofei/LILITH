//! The processes' day files (`<process>.<YYYY-MM-DD>.log`) as a bundle ([`super::bundle`]) and
//! the kept lines ([`super::kept_logs`]) read them: which there are, which cover an incident,
//! and the lines near it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::telemetry::parse_ts;

/// A bundle from a finding holds the log lines this close to one of its occurrences.
pub const INCIDENT_MARGIN: Duration = Duration::from_secs(10 * 60);

/// The process and date of a log's file name `<process>.<YYYY-MM-DD>.log`, when it is one.
pub(super) fn log_name(name: &str) -> Option<(&str, &str)> {
    let (process, date) = name.strip_suffix(".log")?.rsplit_once('.')?;
    let valid = !process.is_empty()
        && process
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && is_date(date);
    valid.then_some((process, date))
}

/// Every log file of `dir` with its process and date.
pub(super) fn log_files(dir: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if let Some((process, date)) = log_name(&name) {
            found.push((process.to_string(), date.to_string()));
        }
    }
    found
}

/// `logs` as paths in `dir`, the core's own first, then by name and date.
fn in_order(dir: &Path, logs: impl IntoIterator<Item = (String, String)>) -> Vec<PathBuf> {
    let mut logs: Vec<(bool, String, String)> = logs
        .into_iter()
        .map(|(process, date)| (process != "lil-core", process, date))
        .collect();
    logs.sort();
    logs.into_iter()
        .map(|(_, process, date)| dir.join(format!("{process}.{date}.log")))
        .collect()
}

/// The newest `<process>.<YYYY-MM-DD>.log` of each process in `dir`.
pub(super) fn newest_logs(dir: &Path) -> Vec<PathBuf> {
    let mut newest: BTreeMap<String, String> = BTreeMap::new();
    for (process, date) in log_files(dir) {
        if newest.get(&process).is_none_or(|d| *d < date) {
            newest.insert(process, date);
        }
    }
    in_order(dir, newest)
}

/// Every log file of `dir` whose (UTC) day holds part of the time within [`INCIDENT_MARGIN`]
/// of one of `times` (Unix ms).
pub(super) fn incident_logs(dir: &Path, times: &[i64]) -> Vec<PathBuf> {
    let margin = i64::try_from(INCIDENT_MARGIN.as_millis()).unwrap_or(i64::MAX);
    // The margin is shorter than a day: each time's window covers its two ends' days.
    let days: BTreeSet<String> = times
        .iter()
        .flat_map(|t| [t.saturating_sub(margin), t.saturating_add(margin)])
        .map(|ms| lil_schema::time::date(ms.div_euclid(1000)))
        .collect();
    in_order(
        dir,
        log_files(dir)
            .into_iter()
            .filter(|(_, date)| days.contains(date)),
    )
}

/// The time (Unix ms) of a log line, from its `timestamp` (`tracing`'s JSON lines start with
/// it); `None` for a line without one.
fn line_time(line: &[u8]) -> Option<i64> {
    const KEY: &[u8] = b"\"timestamp\":\"";
    let head = &line[..line.len().min(128)];
    let at = head.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let rest = &head[at..];
    let end = rest.iter().position(|b| *b == b'"')?;
    parse_ts(std::str::from_utf8(&rest[..end]).ok()?)
}

/// The lines of the log at `path` within [`INCIDENT_MARGIN`] of one of `times` (Unix ms,
/// ascending), a line without a time going with the line before it; the newest `max` bytes of
/// them, from a line start.
pub(super) fn read_near(path: &Path, times: &[i64], max: u64) -> std::io::Result<Vec<u8>> {
    let margin = i64::try_from(INCIDENT_MARGIN.as_millis()).unwrap_or(i64::MAX);
    let near = |at: i64| {
        let i = times.partition_point(|t| *t < at.saturating_sub(margin));
        times
            .get(i)
            .is_some_and(|t| *t <= at.saturating_add(margin))
    };
    let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut kept = Vec::new();
    let mut line = Vec::new();
    let mut keep = false;
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if let Some(at) = line_time(&line) {
            keep = near(at);
        }
        if keep {
            kept.extend_from_slice(&line);
        }
    }
    let max = usize::try_from(max).unwrap_or(usize::MAX);
    if kept.len() > max {
        let cut = kept.len() - max;
        let start = if kept[cut - 1] == b'\n' {
            cut
        } else {
            kept[cut..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(kept.len(), |i| cut + i + 1)
        };
        kept.drain(..start);
    }
    Ok(kept)
}

/// `YYYY-MM-DD` with digits.
fn is_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}
