//! `log_capped` (QA-109, ARCH-117): each process's log files (UTC days, as the files are
//! named), read for the `log_capped` line `lil_platform::logs` writes at a day's cap
//! (`lil_platform::logs::log_days`). Today's file ending with it is a fault at
//! `process:<process>`, keyed by the process's log. Healthy is a day gone right and today not
//! capped: the process's last complete day's file (its newest before today) ended below the cap,
//! and today's, if there is one, hasn't reached it. Anything else (no complete day yet, or the
//! last one capped) is unread: a finding stays open until a whole day has gone by below the
//! cap. The files are only read.

use lil_platform::logs::ProcessDays;
use serde_json::json;

use super::{Component, DetectorFuture, Diagnostics, Observed, Seen};

pub(super) fn run(d: &Diagnostics) -> DetectorFuture<'_> {
    Box::pin(async move {
        let dir = d.env.logs_dir();
        let date = lil_platform::logs::utc_date(d.clock.utc_now());
        let day = date.clone();
        let processes =
            tokio::task::spawn_blocking(move || lil_platform::logs::log_days(&dir, &day))
                .await
                .unwrap_or_default();
        processes
            .into_iter()
            .map(|days| Seen {
                component: Component::Process,
                subject: days.process.clone(),
                key: days.process.clone(),
                observed: observed(&days, &date),
            })
            .collect()
    })
}

/// What one process's `days` show on `date` (module docs).
fn observed(days: &ProcessDays, date: &str) -> Observed {
    match (days.today, &days.last_day) {
        (Some(true), _) => Observed::Fault {
            message: format!(
                "{}'s log reached its {} MiB limit today ({date}); what it logs later today is \
                 lost",
                days.process,
                lil_platform::logs::LOG_CAP_BYTES / (1024 * 1024)
            ),
            data: json!({"date": date}),
        },
        (_, Some((_, false))) => Observed::Healthy,
        _ => Observed::Unread,
    }
}
