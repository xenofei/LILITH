//! `disk_filling` (QA-109): the volumes of the workspace, the local data and the model folder,
//! each at its place `volume:<volume GUID>` (every network share at `volume:network`) and keyed
//! by its volume. A volume is a fault with under [`DISK_LOW_BYTES`] free, or when at the rate it
//! filled over the last [`RATE_WINDOW`] it is full within [`FULL_WITHIN`]; healthy otherwise.
//! The rate needs a read at least [`RATE_WINDOW`] old: until then only the free space counts.
//! A folder whose volume can't be read within [`VOLUME_READ_TIMEOUT`] leaves the volume it was
//! on at its last read unread: its fault goes on, and its rate's reads are kept.
//! Each run also says which places hold one of the folders, and which a folder the suite writes
//! its records to, any but the model folder (`Findings::volumes`): a finding at any other place is
//! not checked any more, and only a full one of the second causes other findings.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde_json::json;

use super::{
    Component, DetectorFuture, Diagnostics, NETWORK_VOLUME, Observed, Place, Seen, VolumeRead, lock,
};

/// What [`super::Folders`] calls the workspace's folder.
pub const WORKSPACE_FOLDER: &str = "the workspace";
/// What [`super::Folders`] calls the model folder.
pub const MODEL_FOLDER: &str = "the model folder";
/// A volume with less free is about to fill (Appendix M "Values").
pub const DISK_LOW_BYTES: u64 = 1024 * 1024 * 1024;
/// A volume full within this, at its current rate, is about to fill (Appendix M "Values").
pub const FULL_WITHIN: Duration = Duration::from_secs(60 * 60);
/// The rate is that of this long (Appendix M "Values").
pub const RATE_WINDOW: Duration = Duration::from_secs(15 * 60);
/// A run waits this long for its volume reads; a folder not read by then is unread this run.
pub const VOLUME_READ_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) fn run(d: &Diagnostics) -> DetectorFuture<'_> {
    Box::pin(async move {
        let Some(sources) = d.detector_sources() else {
            return Vec::new();
        };
        let (folders, read) = ((sources.folders)(), sources.volume.clone());
        let listed = folders.clone();
        let reading = lock(&d.detectors.memory).reading.clone();
        // A volume read can block (a sleeping disk, a share): each folder's runs off the
        // runtime, all within one VOLUME_READ_TIMEOUT. A read still running from an earlier
        // run isn't started again.
        let tasks: Vec<_> = folders
            .into_iter()
            .map(|(what, folder)| {
                let task = lock(&reading).insert(folder.clone()).then(|| {
                    let (read, reading, folder) = (read.clone(), reading.clone(), folder.clone());
                    tokio::task::spawn_blocking(move || {
                        let got = read(&folder);
                        lock(&reading).remove(&folder);
                        got
                    })
                });
                (what, folder, task)
            })
            .collect();
        let deadline = tokio::time::Instant::now() + VOLUME_READ_TIMEOUT;
        let mut volumes: BTreeMap<String, (VolumeRead, Vec<&'static str>)> = BTreeMap::new();
        let (mut read_on, mut unread) = (Vec::new(), Vec::new());
        for (what, folder, task) in tasks {
            let got = match task {
                Some(task) => match tokio::time::timeout_at(deadline, task).await {
                    Ok(Ok(got)) => got,
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(_) => Err("the read timed out".to_string()),
                },
                None => Err("an earlier read still runs".to_string()),
            };
            match got {
                Ok(v) => {
                    read_on.push((folder, (v.id.clone(), v.network)));
                    volumes
                        .entry(v.id.clone())
                        .or_insert_with(|| (v, Vec::new()))
                        .1
                        .push(what);
                }
                Err(why) => {
                    tracing::debug!(what, why, "disk_filling can't read a folder's volume");
                    unread.push(folder);
                }
            }
        }
        let now = d.clock.monotonic();
        let mut memory = lock(&d.detectors.memory);
        memory.folder_volumes.extend(read_on);
        // None while the volume of one of them was never read: which places they are can't be told.
        let places = |of: &dyn Fn(&str) -> bool| -> Option<BTreeSet<String>> {
            listed
                .iter()
                .filter(|(what, _)| of(what))
                .map(|(_, folder)| {
                    let (id, network) = memory.folder_volumes.get(folder)?;
                    Some(Place::new(Component::Volume, &subject(id, *network)).to_string())
                })
                .collect()
        };
        let written = places(&|what| what != MODEL_FOLDER);
        // Nor can it with no workspace among them, as its drive may only be away, or with the model
        // folder not known.
        let all =
            !sources.models_unread && listed.iter().any(|(what, _)| *what == WORKSPACE_FOLDER);
        let looked_at = all.then(|| places(&|_| true)).flatten();
        // A folder not read now leaves the volume it was on unread, unless another folder read it.
        let unread: BTreeMap<String, bool> = unread
            .iter()
            .filter_map(|folder| memory.folder_volumes.get(folder).cloned())
            .filter(|(id, _)| !volumes.contains_key(id))
            .collect();
        memory
            .volumes
            .retain(|id, _| volumes.contains_key(id) || unread.contains_key(id));
        let mut seen: Vec<Seen> = volumes
            .into_values()
            .map(|(v, what)| {
                let history = memory.volumes.entry(v.id.clone()).or_default();
                history.push_back((now, v.free_bytes));
                // One read at least the window old is kept: the rate's start.
                while history
                    .get(1)
                    .is_some_and(|(at, _)| now.saturating_sub(*at) >= RATE_WINDOW)
                {
                    history.pop_front();
                }
                let start = history
                    .front()
                    .filter(|(at, _)| now.saturating_sub(*at) >= RATE_WINDOW)
                    .copied();
                Seen {
                    component: Component::Volume,
                    subject: subject(&v.id, v.network),
                    key: v.id.clone(),
                    observed: judge(&v, start, now, &what),
                }
            })
            .collect();
        seen.extend(unread.into_iter().map(|(id, network)| Seen {
            component: Component::Volume,
            subject: subject(&id, network),
            key: id,
            observed: Observed::Unread,
        }));
        drop(memory);
        d.change(|f, _, fx| f.volumes(looked_at, written, fx));
        seen
    })
}

/// A volume's place subject: its GUID, or for every network share [`NETWORK_VOLUME`].
fn subject(id: &str, network: bool) -> String {
    if network { NETWORK_VOLUME } else { id }.to_string()
}

/// The volume `v`, read now, whose read `start` (when there is one) is at least the window old.
fn judge(
    v: &VolumeRead,
    start: Option<(Duration, u64)>,
    now: Duration,
    what: &[&'static str],
) -> Observed {
    let holds = match what {
        [] => "a folder of the suite".to_string(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let free = v.free_bytes;
    if free < DISK_LOW_BYTES {
        return Observed::Fault {
            message: format!(
                "The volume that holds {holds} has under 1 GiB free ({} MiB)",
                free / (1024 * 1024)
            ),
            data: json!({"free_bytes": free}),
        };
    }
    let Some((then, was)) = start else {
        return Observed::Healthy;
    };
    let secs = now.saturating_sub(then).as_secs_f64();
    let used = was.saturating_sub(free);
    if used == 0 || secs <= 0.0 {
        return Observed::Healthy;
    }
    #[allow(clippy::cast_precision_loss)] // byte counts: a rate needs no exact figure
    let left = free as f64 / (used as f64 / secs);
    if left >= FULL_WITHIN.as_secs_f64() {
        return Observed::Healthy;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // under an hour
    let minutes = (left / 60.0).floor() as u64;
    Observed::Fault {
        message: format!(
            "The volume that holds {holds} fills in about {minutes} minutes at the rate of the \
             last 15 minutes ({} MiB free)",
            free / (1024 * 1024)
        ),
        data: json!({"free_bytes": free, "minutes_left": minutes}),
    }
}
