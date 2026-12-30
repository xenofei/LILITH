//! Time behind a trait so tests never sleep (QA-031). `lil-testkit` supplies `FakeClock`.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{
    DYNAMIC_TIME_ZONE_INFORMATION, FileTimeToSystemTime, GetDynamicTimeZoneInformation,
    SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx, TIME_ZONE_ID_INVALID,
};

/// The two clocks the core reads. Monotonic time is for durations and deadlines (event
/// history, timeouts); UTC time is for stamps people read.
pub trait Clock: Send + Sync + std::fmt::Debug {
    /// Time since an arbitrary fixed origin. Never decreases.
    fn monotonic(&self) -> Duration;
    /// The wall clock.
    fn utc_now(&self) -> SystemTime;
    /// Local time minus UTC at the instant `utc`, in seconds, daylight saving time included
    /// (the local calendar month of CORE-012).
    fn local_offset_secs(&self, utc: SystemTime) -> i32;
    /// How long this PC has slept or hibernated since it started: on Windows the interrupt-time
    /// bias, `QueryInterruptTime` minus `QueryUnbiasedInterruptTime`, which grows by exactly the
    /// time asleep and never with a wall-clock step (ARCH-127; plan 4a clarification,
    /// 2026-10-25). Only its growth means anything. `None` when it can't be read now, and
    /// always for a clock that can't tell.
    fn slept(&self) -> Option<Duration> {
        None
    }
}

/// The real clocks. `monotonic` is the time since construction.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> SystemClock {
        SystemClock {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock::new()
    }
}

impl Clock for SystemClock {
    fn monotonic(&self) -> Duration {
        self.start.elapsed()
    }

    fn utc_now(&self) -> SystemTime {
        SystemTime::now()
    }

    /// Through the Windows time-zone API with the current dynamic time zone, so each year's
    /// daylight rules apply. If the API fails (an instant outside the years `SYSTEMTIME` can
    /// hold, or no time zone), the offset is 0: UTC.
    fn local_offset_secs(&self, utc: SystemTime) -> i32 {
        system_local_offset(utc).unwrap_or(0)
    }

    fn slept(&self) -> Option<Duration> {
        interrupt_time_bias()
    }
}

/// `QueryInterruptTime` minus `QueryUnbiasedInterruptTime`: the time spent asleep or
/// hibernated since boot; `None` when the unbiased time can't be read. The unbiased time is
/// read first, so a read never comes out negative (a negative difference is taken as zero
/// anyway).
fn interrupt_time_bias() -> Option<Duration> {
    use windows::Win32::System::WindowsProgramming::{
        QueryInterruptTime, QueryUnbiasedInterruptTime,
    };
    let mut unbiased = 0u64;
    // SAFETY: plain queries; `unbiased` is a valid out-pointer for the call.
    let biased = unsafe {
        if !QueryUnbiasedInterruptTime(&mut unbiased).as_bool() {
            return None;
        }
        QueryInterruptTime()
    };
    // Both in 100 ns units.
    Some(Duration::from_nanos(
        biased.saturating_sub(unbiased).saturating_mul(100),
    ))
}

/// When Windows started, by the clock as it is set now, in 100 ns ticks since 1601 (a `FILETIME`,
/// as [`ProcessInspector::started`](crate::process::ProcessInspector::started) gives). A shutdown
/// with Fast Startup, sleep and hibernation don't end the count, so after such a shutdown it is an
/// earlier start. A clock that is set later moves it by as much.
pub fn windows_started() -> u64 {
    use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows::Win32::System::WindowsProgramming::QueryInterruptTime;
    // SAFETY: plain queries.
    let (now, up) = unsafe { (GetSystemTimeAsFileTime(), QueryInterruptTime()) };
    (ticks(&now) as u64).saturating_sub(up)
}

/// 100-ns intervals between 1601-01-01 (the `FILETIME` origin) and 1970-01-01.
const FILETIME_UNIX_EPOCH: i128 = 116_444_736_000_000_000;

fn to_filetime(t: SystemTime) -> Option<FILETIME> {
    let ticks = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => FILETIME_UNIX_EPOCH + (d.as_nanos() / 100) as i128,
        Err(e) => FILETIME_UNIX_EPOCH - (e.duration().as_nanos() / 100) as i128,
    };
    let ticks = u64::try_from(ticks).ok()?;
    Some(FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    })
}

fn ticks(ft: &FILETIME) -> i64 {
    ((u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)) as i64
}

fn system_local_offset(utc: SystemTime) -> Option<i32> {
    let ft = to_filetime(utc)?;
    let mut tz = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: `tz` is a valid out-pointer for the call.
    if unsafe { GetDynamicTimeZoneInformation(&mut tz) } == TIME_ZONE_ID_INVALID {
        return None;
    }
    let mut utc_st = SYSTEMTIME::default();
    let mut local_st = SYSTEMTIME::default();
    let (mut utc_ft, mut local_ft) = (FILETIME::default(), FILETIME::default());
    // SAFETY: every pointer is to a live local of the type the call expects.
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc_st).ok()?;
        SystemTimeToTzSpecificLocalTimeEx(Some(&tz), &utc_st, &mut local_st).ok()?;
        // Both sides go through SYSTEMTIME, which keeps only milliseconds, so the difference
        // is exact.
        SystemTimeToFileTime(&utc_st, &mut utc_ft).ok()?;
        SystemTimeToFileTime(&local_st, &mut local_ft).ok()?;
    }
    i32::try_from((ticks(&local_ft) - ticks(&utc_ft)) / 10_000_000).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    /// The real interrupt-time bias reads, and is sane: below the time since boot, and not
    /// going back by more than the jitter between its two calls (the reads aren't atomic, so
    /// strict non-decrease isn't asserted). Read-only.
    #[test] // spec: ARCH-127
    fn system_clock_slept_is_below_the_uptime() {
        use windows::Win32::System::SystemInformation::GetTickCount64;
        let clock = SystemClock::new();
        let first = clock.slept().expect("the interrupt-time bias reads");
        // SAFETY: a plain query.
        let uptime = Duration::from_millis(unsafe { GetTickCount64() });
        assert!(first < uptime, "slept {first:?}, up {uptime:?}");
        let second = clock.slept().expect("the interrupt-time bias reads");
        assert!(
            second + Duration::from_millis(50) >= first,
            "{second:?} after {first:?}"
        );
    }

    /// Windows started before this process, and as long ago as Windows' own coarser count says.
    #[test] // spec: ARCH-074
    fn windows_started_before_this_process_and_by_its_own_count() {
        use crate::process::{ProcessInspector as _, SystemInspector};
        use windows::Win32::System::SystemInformation::GetTickCount64;
        let started = windows_started();
        let this = SystemInspector.started(std::process::id()).unwrap();
        assert!(started < this, "{started}, this process {this}");
        // SAFETY: a plain query.
        let up = Duration::from_millis(unsafe { GetTickCount64() });
        let now = ticks(&to_filetime(SystemTime::now()).unwrap()) as u64;
        let counted = now - (up.as_nanos() / 100) as u64;
        assert!(
            started.abs_diff(counted) < 5 * 10_000_000,
            "{started}, {counted}"
        );
    }

    #[test] // spec: QA-031
    fn system_clock_monotonic_never_decreases() {
        let clock = SystemClock::new();
        let mut last = clock.monotonic();
        for _ in 0..1000 {
            let now = clock.monotonic();
            assert!(now >= last, "{now:?} < {last:?}");
            last = now;
        }
        assert!(clock.utc_now() > UNIX_EPOCH);
    }
}
