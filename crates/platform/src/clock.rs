//! The clock: the local time for the log, and how long the process has run for the startup trace.

#![cfg_attr(
    any(windows, target_os = "linux"),
    expect(
        unsafe_code,
        reason = "FFI: the Windows clock and cycle counter calls, and libc's time and localtime_r on Linux"
    )
)]

/// A date and time.
pub struct LocalTime {
    /// The year.
    pub year: u16,
    /// The month, from 1 to 12.
    pub month: u16,
    /// The day of the month, from 1.
    pub day: u16,
    /// The hour, from 0 to 23.
    pub hour: u16,
    /// The minute, from 0 to 59.
    pub minute: u16,
    /// The second, from 0 to 59.
    pub second: u16,
    /// The millisecond, from 0 to 999.
    pub millisecond: u16,
}

/// The local time (on Windows, the system's zone).
#[cfg(windows)]
pub fn local_time() -> LocalTime {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t = SYSTEMTIME::default();
    // SAFETY: GetLocalTime only writes the SYSTEMTIME it is given.
    unsafe { GetLocalTime(&mut t) };
    LocalTime {
        year: t.wYear,
        month: t.wMonth,
        day: t.wDay,
        hour: t.wHour,
        minute: t.wMinute,
        second: t.wSecond,
        millisecond: t.wMilliseconds,
    }
}

/// Elsewhere, UTC: the zone is not read.
#[cfg(not(windows))]
pub fn local_time() -> LocalTime {
    let now = system_now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = i64::try_from(now.as_secs()).unwrap_or(i64::MAX);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (year, month, day) = pg_model::date::civil(days);
    LocalTime {
        year: field(year),
        month: field(month),
        day: field(day),
        hour: field(rem / 3600),
        minute: field(rem % 3600 / 60),
        second: field(rem % 60),
        millisecond: field(now.subsec_millis()),
    }
}

/// The local zone's offset from UTC in whole minutes, east positive (`60` is UTC+1). Windows takes the local and the UTC
/// wall clock in one call each and rounds their difference to the minute; Linux asks the C library for the zone's
/// `tm_gmtoff` at this moment. Elsewhere the zone is not read, and the offset is 0.
#[cfg(windows)]
pub fn utc_offset_minutes() -> i32 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    let (mut local, mut utc) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: each call only writes the SYSTEMTIME it is given.
    unsafe {
        GetLocalTime(&mut local);
        GetSystemTime(&mut utc);
    }
    offset_minutes(wall_seconds(&local), wall_seconds(&utc))
}

/// The local zone's offset from UTC in whole minutes, east positive (see the Windows version). Linux reads the zone of
/// this moment from the C library.
#[cfg(target_os = "linux")]
pub fn utc_offset_minutes() -> i32 {
    // SAFETY: time with a null pointer only returns the current time; localtime_r reads the time_t it is given by
    // reference and writes only the tm it is given, which is zeroed first. A null result is the library's failure.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm = std::mem::zeroed::<libc::tm>();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return 0;
        }
        i32::try_from(tm.tm_gmtoff / 60).unwrap_or(0)
    }
}

/// Elsewhere the zone is not read: UTC.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn utc_offset_minutes() -> i32 {
    0
}

/// Seconds since the epoch of a `SYSTEMTIME` read as a wall-clock date and time (no zone), or `None` for an impossible one.
#[cfg(windows)]
fn wall_seconds(t: &windows_sys::Win32::Foundation::SYSTEMTIME) -> Option<i64> {
    pg_model::date::wall_clock_seconds(
        i64::from(t.wYear),
        i64::from(t.wMonth),
        i64::from(t.wDay),
        i64::from(t.wHour),
        i64::from(t.wMinute),
        i64::from(t.wSecond),
    )
}

/// The offset in whole minutes: the local wall clock less the UTC one, rounded to the nearest minute. 0 when either time
/// is impossible.
#[cfg(windows)]
fn offset_minutes(local: Option<i64>, utc: Option<i64>) -> i32 {
    let Some(diff) = local.zip(utc).map(|(local, utc)| local - utc) else { return 0 };
    // Half a minute rounds away from zero: the integer division then truncates toward zero.
    let minutes = (diff + diff.signum() * 30) / 60;
    i32::try_from(minutes).unwrap_or(0)
}

/// The wall clock. This is the one read of it in the workspace (`clippy.toml` disallows `SystemTime::now` elsewhere);
/// everything that needs the time, the logging pipeline included, goes through [`unix_now_ms`] or [`unix_now`].
#[expect(clippy::disallowed_methods, reason = "the one wall-clock read; other crates take the time from this module")]
fn system_now() -> std::time::SystemTime {
    std::time::SystemTime::now()
}

/// The Unix time in milliseconds (`u64`), for the logs' records. A clock before the epoch reads as 0, and a time past
/// `u64::MAX` milliseconds saturates; neither happens on a working clock.
pub fn unix_now_ms() -> u64 {
    system_now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The Unix time in nanoseconds, for a name that must differ from every other one this process makes (a sort's folder).
/// A clock before the epoch reads as 0.
pub fn unix_now_nanos() -> u128 {
    system_now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// The Unix time in whole seconds, as the database and the notices store it (`i64`), from [`unix_now_ms`]. A clock
/// before the epoch reads as 0, and a time past `i64::MAX` seconds saturates; neither happens on a working clock.
pub fn unix_now() -> i64 {
    i64::try_from(unix_now_ms() / 1000).unwrap_or(i64::MAX)
}

/// A calendar field as the Windows API holds it (`SYSTEMTIME`'s fields are `u16`). The fallback is for a year past 65535,
/// which the clock can't reach in practice.
#[cfg(not(windows))]
fn field<T: TryInto<u16>>(value: T) -> u16 {
    value.try_into().unwrap_or(u16::MAX)
}

/// Milliseconds since the process was created, where the system reports the creation time (Windows). Elsewhere, and on
/// Windows when that time can't be read, since the first call (see [`age_origin`]).
#[cfg(windows)]
pub fn process_age_ms() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user, mut now) = (zero, zero, zero, zero, zero);
    // SAFETY: both only write the FILETIMEs they are given; the pseudo-handle of this process needs no closing.
    let known = unsafe {
        let known = GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user);
        GetSystemTimePreciseAsFileTime(&mut now);
        known
    };
    // Without the creation time, the age would be the system's whole clock: the first call's origin stands in for it.
    if known == 0 {
        return since_first_call_ms();
    }
    // FILETIME counts 100 ns.
    pg_model::num::size(ticks(now).saturating_sub(ticks(created))) / 1e4
}

/// What [`process_age_ms`] counts from, for the records that name it: the process's creation, or the first call.
pub fn age_origin() -> &'static str {
    if cfg!(windows) { "process start" } else { "first call" }
}

/// Milliseconds since the first call, which the startup trace makes at its first stage.
fn since_first_call_ms() -> f64 {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() * 1e3
}

/// The CPU cycles this process's threads have run, user and kernel (on Windows; `None` elsewhere). Unlike the wall
/// clock, it does not count the time other processes take the cores, so the profiling probes compare work with it.
#[cfg(windows)]
pub fn process_cycles() -> Option<u64> {
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    use windows_sys::Win32::System::WindowsProgramming::QueryProcessCycleTime;
    let mut cycles = 0u64;
    // SAFETY: QueryProcessCycleTime only writes the u64 it is given; the pseudo-handle of this process needs no closing.
    let ok = unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut cycles) };
    (ok != 0).then_some(cycles)
}

/// Not counted elsewhere.
#[cfg(not(windows))]
pub fn process_cycles() -> Option<u64> {
    None
}

/// Elsewhere, since the first call (see [`age_origin`]).
#[cfg(not(windows))]
pub fn process_age_ms() -> f64 {
    since_first_call_ms()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_are_the_milliseconds_in_whole_seconds() {
        // Three reads in order: the seconds read between two of them agree with the milliseconds read between them.
        let before = unix_now();
        let ms = unix_now_ms();
        let after = unix_now();
        let secs = i64::try_from(ms / 1000).unwrap_or(i64::MAX);
        assert!(before <= secs && secs <= after, "{before} <= {secs} <= {after}");
    }

    // Every zone is within -14 to +14 hours; the offset is read as a number of minutes, so the bound is in minutes.
    #[test]
    fn the_utc_offset_is_within_the_zones_range() {
        let offset = utc_offset_minutes();
        assert!((-840..=840).contains(&offset), "{offset} minutes");
    }

    #[test]
    fn the_local_time_is_a_valid_date() {
        let now = local_time();
        assert!(now.year >= 2020, "year {}", now.year);
        assert!((1..=12).contains(&now.month), "month {}", now.month);
        assert!((1..=31).contains(&now.day), "day {}", now.day);
        assert!(now.hour < 24 && now.minute < 60 && now.second < 60 && now.millisecond < 1000);
    }
}
