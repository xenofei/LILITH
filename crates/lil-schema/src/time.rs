//! UTC dates for manifests, logs and run ids (Appendix E "Dates"): written from Unix seconds,
//! and read to Unix milliseconds. Pure functions, proleptic Gregorian calendar, no time-zone
//! data.

/// `(year, month 1–12, day 1–31)` of a day count since 1970-01-01 (Hinnant's `civil_from_days`).
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Days since 1970-01-01 of a year, month (1–12) and day (Hinnant's `days_from_civil`). A day
/// the month doesn't have counts on from its first: 31 February is 2 or 3 March.
pub fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400); // [0, 399]
    let mp = i64::from((month + 9) % 12); // [0, 11], March is 0
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `(year, month, day, hour, minute, second)` in UTC.
fn parts(unix_secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = unix_secs.div_euclid(86_400);
    let secs = unix_secs.rem_euclid(86_400) as u32;
    let (y, m, d) = civil_from_days(days);
    (y, m, d, secs / 3600, secs / 60 % 60, secs % 60)
}

/// `YYYY-MM-DD`.
pub fn date(unix_secs: i64) -> String {
    let (y, m, d, ..) = parts(unix_secs);
    format!("{y:04}-{m:02}-{d:02}")
}

/// RFC 3339 `YYYY-MM-DDTHH:MM:SSZ`.
pub fn rfc3339(unix_secs: i64) -> String {
    let (y, m, d, h, mi, s) = parts(unix_secs);
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// `YYYY-MM`, the month of a log file name.
pub fn year_month(unix_secs: i64) -> String {
    let (y, m, ..) = parts(unix_secs);
    format!("{y:04}-{m:02}")
}

/// `YYYYMMDDTHHMMSSZ`, the set-aside and conflict suffix.
pub fn compact(unix_secs: i64) -> String {
    let (y, m, d, h, mi, s) = parts(unix_secs);
    format!("{y:04}{m:02}{d:02}T{h:02}{mi:02}{s:02}Z")
}

/// `r_<yyyymmdd>_<hhmm>`, a run id before any collision suffix.
pub fn run_id(unix_secs: i64) -> String {
    let (y, m, d, h, mi, _) = parts(unix_secs);
    format!("r_{y:04}{m:02}{d:02}_{h:02}{mi:02}")
}

/// Whether `s` has the shape `YYYY-MM-DD`, digits and hyphens. Only the shape: `2026-13-99`
/// has it too ([`parse_date`] asks the calendar).
pub fn is_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` date the calendar has; `None` for any other text.
pub fn parse_date(s: &str) -> Option<i64> {
    if !is_date(s) {
        return None;
    }
    let (y, m, d) = (
        s[..4].parse().ok()?,
        s[5..7].parse().ok()?,
        s[8..].parse().ok()?,
    );
    let days = days_from_civil(y, m, d);
    // A month or day the calendar doesn't have comes back as another date.
    (civil_from_days(days) == (y, m, d)).then_some(days)
}

/// Unix milliseconds of an RFC 3339 time: `YYYY-MM-DDTHH:MM:SS`, an optional fraction (cut
/// after the milliseconds), then `Z` or `±HH:MM`; `T` and `Z` in upper case, a date the calendar
/// has. Second 60 (a leap second, which Unix time doesn't count) reads as 59. `None` for any
/// other text.
pub fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let days = parse_date(s.get(..10)?)?;
    let (h, mi, sec) = (two_digits(b, 11)?, two_digits(b, 14)?, two_digits(b, 17)?);
    if h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut rest = &b[19..];
    let mut ms = 0;
    if let [b'.', tail @ ..] = rest {
        let digits = tail.iter().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        let (fraction, after) = tail.split_at(digits);
        for i in 0..3 {
            ms = ms * 10 + fraction.get(i).map_or(0, |c| i64::from(c - b'0'));
        }
        rest = after;
    }
    let offset_min = match *rest {
        [b'Z'] => 0,
        [sign @ (b'+' | b'-'), _, _, b':', _, _] => {
            let (oh, om) = (two_digits(rest, 1)?, two_digits(rest, 4)?);
            if oh > 23 || om > 59 {
                return None;
            }
            let min = oh * 60 + om;
            if sign == b'-' { -min } else { min }
        }
        _ => return None,
    };
    let secs = days * 86_400 + h * 3600 + (mi - offset_min) * 60 + sec.min(59);
    Some(secs * 1000 + ms)
}

/// The number of the two ASCII digits at `at`.
fn two_digits(b: &[u8], at: usize) -> Option<i64> {
    match *b.get(at..at + 2)? {
        [t @ b'0'..=b'9', o @ b'0'..=b'9'] => Some(i64::from(t - b'0') * 10 + i64::from(o - b'0')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: CORE-039
    fn utc_dates_cover_leap_years_and_month_ends() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        // 2028-02-29T12:00:00Z (a leap day).
        assert_eq!(date(1_835_438_400), "2028-02-29");
        assert_eq!(date(1_835_438_400 + 86_400), "2028-03-01");
        assert_eq!(rfc3339(946_684_799), "1999-12-31T23:59:59Z");
        assert_eq!(rfc3339(946_684_800), "2000-01-01T00:00:00Z");
        // 2000 is a leap year, 2100 is not.
        assert_eq!(date(951_782_400), "2000-02-29");
        assert_eq!(date(4_107_542_400), "2100-03-01");
        assert_eq!(date(4_107_542_400 - 86_400), "2100-02-28");
        // Month ends.
        assert_eq!(date(1_790_812_799), "2026-09-30");
        assert_eq!(date(1_790_812_800), "2026-10-01");
        assert_eq!(year_month(1_790_812_799), "2026-09");
        assert_eq!(year_month(1_790_812_800), "2026-10");
        assert_eq!(compact(946_684_799), "19991231T235959Z");
        // Before 1970.
        assert_eq!(rfc3339(-1), "1969-12-31T23:59:59Z");
    }

    #[test] // spec: ARCH-042
    fn run_ids_use_utc_minutes() {
        // 2026-10-03T14:00:59Z
        assert_eq!(run_id(1_791_036_059), "r_20261003_1400");
        assert_eq!(run_id(1_791_036_060), "r_20261003_1401");
        assert_eq!(run_id(946_684_799), "r_19991231_2359");
        assert!(crate::refs::is_run_id(&run_id(1_791_036_059)));
    }

    #[test] // spec: CORE-146
    fn rfc_3339_times_read_strictly_to_milliseconds() {
        // 2026-10-29T02:00:05Z and 2028-02-29T12:00:00Z.
        const T: i64 = 1_793_239_205_000;
        const LEAP_DAY: i64 = 1_835_438_400_000;
        for (text, want) in [
            ("1970-01-01T00:00:00Z", Some(0)),
            ("2026-10-29T02:00:05Z", Some(T)),
            // Offsets: the largest cross a day either way.
            ("2026-10-29T04:00:05+02:00", Some(T)),
            ("2026-10-28T23:30:05-02:30", Some(T)),
            ("2026-10-29T02:00:05-00:00", Some(T)),
            ("2026-10-30T01:59:05+23:59", Some(T)),
            ("2026-10-28T02:01:05-23:59", Some(T)),
            ("2026-10-29T02:00:05+24:00", None),
            ("2026-10-29T02:00:05+99:99", None),
            ("2026-10-29T02:00:05+02:60", None),
            ("2026-10-29T02:00:05+0200", None),
            ("2026-10-29T02:00:05++2:00", None),
            ("2026-10-29T02:00:05Z+02:00", None),
            // Fractions: cut after the milliseconds, never rounded.
            ("2026-10-29T02:00:05.5Z", Some(T + 500)),
            ("2026-10-29T02:00:05.25+00:00", Some(T + 250)),
            (
                "2026-10-29T02:00:05.0019999999999999999999999Z",
                Some(T + 1),
            ),
            ("2026-10-29T02:00:05.Z", None),
            ("2026-10-29T02:00:05.5", None),
            ("2026-10-29T02:00:05,5Z", None),
            // The calendar.
            ("2026-02-31T12:00:00Z", None),
            ("2026-04-31T12:00:00Z", None),
            ("2026-01-00T12:00:00Z", None),
            ("2026-00-10T12:00:00Z", None),
            ("2026-13-10T12:00:00Z", None),
            ("2026-99-99T12:00:00Z", None),
            ("2028-02-29T12:00:00Z", Some(LEAP_DAY)),
            ("2027-02-29T12:00:00Z", None),
            ("2000-02-29T00:00:00Z", Some(951_782_400_000)),
            ("2100-02-29T12:00:00Z", None),
            // Second 60 reads as 59, the fraction kept; 61 doesn't read.
            ("2016-12-31T23:59:60Z", Some(1_483_228_799_000)),
            ("2016-12-31T23:59:60.5Z", Some(1_483_228_799_500)),
            ("2016-12-31T23:59:61Z", None),
            ("2026-10-29T24:00:00Z", None),
            ("2026-10-29T02:60:00Z", None),
            // Before 1970, and the first and last year four digits hold.
            ("1969-12-31T23:59:59Z", Some(-1000)),
            ("1969-12-31T23:59:59.250Z", Some(-750)),
            ("0000-01-01T00:00:00Z", Some(-62_167_219_200_000)),
            ("9999-12-31T23:59:59.999-23:59", Some(253_402_387_139_999)),
            ("12026-10-29T02:00:05Z", None),
            ("-026-10-29T02:00:05Z", None),
            ("+026-10-29T02:00:05Z", None),
            // Any other text.
            ("", None),
            ("Z", None),
            ("2026-10-29", None),
            ("2026-10-29T02:00:05", None),
            ("2026-10-29 02:00:05Z", None),
            ("2026-10-29t02:00:05Z", None),
            ("2026-10-29T02:00:05z", None),
            ("2026-10-29T02:00:05Z\n", None),
            ("2026-10-29T0é:00:05Z", None),
            ("2026-10-é9T02:00:05Z", None),
            ("2026-10-2éT02:00:05Z", None),
            ("2026-10-29T02:00:05é", None),
            ("2026-10-29T02:00:05.5é", None),
            ("２０２６-10-29T02:00:05Z", None),
        ] {
            assert_eq!(parse_rfc3339_ms(text), want, "{text:?}");
        }
    }

    #[test] // spec: CORE-039
    fn every_day_of_the_calendar_goes_there_and_back() {
        // 0000-01-01 to 9999-12-31: each day once, in order.
        let (first, last) = (days_from_civil(0, 1, 1), days_from_civil(9999, 12, 31));
        for days in first..=last {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days, "{y}-{m}-{d}");
        }
        assert_eq!(parse_date("9999-12-31"), Some(last));
        assert_eq!(parse_date("2026-10-291"), None);
    }
}
