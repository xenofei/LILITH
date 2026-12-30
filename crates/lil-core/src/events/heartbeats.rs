//! Apps' heartbeats (Appendix M "App reports"; QA-117): the last `{heartbeat}` report of each
//! app's detector, by caller and heartbeat name, with its interval. `app/diagnostics.report`
//! records one ([`AppHeartbeats::beat`]); Diagnostics reads them ([`AppHeartbeats::all`]) to
//! tell a late one (twice its interval, `diagnostics.heartbeat_missed`). Part of the event bus
//! ([`super::EventBus::app_heartbeats`]), so the router records them without naming
//! `diagnostics`. Kept in memory: they end with the core.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// One app detector's last heartbeat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppHeartbeat {
    /// The caller kind that sent it, such as `ui:image`.
    pub caller: String,
    /// The heartbeat's name, such as `frozen_interface`.
    pub name: String,
    /// How often it comes (Appendix M "Values").
    pub interval: Duration,
    /// When it last came, on the core's monotonic clock.
    pub last_monotonic: Duration,
    /// When it last came, on the core's wall clock.
    pub last_run: SystemTime,
}

/// Every app detector's last heartbeat (module docs). Cheap to clone; every clone is the same.
#[derive(Clone, Default)]
pub struct AppHeartbeats {
    beats: Arc<Mutex<BTreeMap<(String, String), AppHeartbeat>>>,
}

impl AppHeartbeats {
    /// `caller`'s heartbeat `name`, which comes every `interval`, came now.
    pub fn beat(
        &self,
        caller: &str,
        name: &str,
        interval: Duration,
        monotonic: Duration,
        utc: SystemTime,
    ) {
        let beat = AppHeartbeat {
            caller: caller.to_string(),
            name: name.to_string(),
            interval,
            last_monotonic: monotonic,
            last_run: utc,
        };
        self.beats
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((caller.to_string(), name.to_string()), beat);
    }

    /// Every last heartbeat, by caller then name.
    pub fn all(&self) -> Vec<AppHeartbeat> {
        self.beats
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-117
    fn the_last_heartbeat_of_each_caller_and_name_is_kept() {
        let beats = AppHeartbeats::default();
        let every = Duration::from_secs(600);
        let at = |s: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        beats.beat(
            "ui:image",
            "frozen_interface",
            every,
            Duration::from_secs(1),
            at(1),
        );
        beats.beat(
            "ui:video",
            "frozen_interface",
            every,
            Duration::from_secs(2),
            at(2),
        );
        beats.clone().beat(
            "ui:image",
            "frozen_interface",
            every,
            Duration::from_secs(3),
            at(3),
        );
        let all = beats.all();
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(all[0].caller, "ui:image");
        assert_eq!(all[0].last_monotonic, Duration::from_secs(3));
        assert_eq!(all[0].last_run, at(3));
        assert_eq!(all[1].caller, "ui:video");
        assert_eq!(all[1].interval, every);
    }
}
