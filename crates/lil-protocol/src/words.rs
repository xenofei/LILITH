//! Plain words the core and its modules share for the owner (APP-146): how long something has
//! taken, said the same way in a toast and in a diagnostics finding.

/// `n` with the noun that fits it: "1 orphan", "2 orphans", "0 orphans".
pub fn counted(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// "is" for one, "are" for any other count.
pub fn is_are(n: usize) -> &'static str {
    if n == 1 { "is" } else { "are" }
}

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
    use super::{counted, elapsed_text, is_are};

    #[test] // spec: APP-146
    fn elapsed_reads_seconds_minutes_and_hours() {
        assert_eq!(elapsed_text(0), "0 s");
        assert_eq!(elapsed_text(45), "45 s");
        assert_eq!(elapsed_text(184), "3 min 4 s");
        assert_eq!(elapsed_text(120), "2 min");
        assert_eq!(elapsed_text(3900), "1 h 5 min");
        assert_eq!(elapsed_text(7200), "2 h");
    }

    #[test] // spec: APP-146
    fn a_count_takes_the_noun_that_fits_it() {
        assert_eq!(counted(1, "orphan", "orphans"), "1 orphan");
        assert_eq!(counted(2, "orphan", "orphans"), "2 orphans");
        assert_eq!(counted(0, "orphan", "orphans"), "0 orphans");
        assert_eq!(is_are(1), "is");
        assert_eq!(is_are(3), "are");
    }
}
