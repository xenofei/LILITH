//! Plain words the core and its modules share for the owner (APP-146): how long something has
//! taken, said the same way in a toast and in a diagnostics finding.

/// `secs` as "45 s", "3 min 4 s" or "1 h 5 min".
pub fn elapsed_text(secs: i64) -> String {
    let s = secs.max(0);
    match s {
        0..60 => format!("{s} s"),
        60..3600 if s % 60 == 0 => format!("{} min", s / 60),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ if (s % 3600) / 60 == 0 => format!("{} h", s / 3600),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::elapsed_text;

    #[test] // spec: APP-146
    fn elapsed_reads_seconds_minutes_and_hours() {
        assert_eq!(elapsed_text(0), "0 s");
        assert_eq!(elapsed_text(45), "45 s");
        assert_eq!(elapsed_text(184), "3 min 4 s");
        assert_eq!(elapsed_text(120), "2 min");
        assert_eq!(elapsed_text(3900), "1 h 5 min");
        assert_eq!(elapsed_text(7200), "2 h");
    }
}
