#![allow(unsafe_code)]

use alloc::string::String;
use core::ptr;

use companion::calendar::{Date, DateTime};
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::Globalization::{
    DATE_LONGDATE, DATE_SHORTDATE, GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx,
    LOCALE_IFIRSTDAYOFWEEK, LOCALE_SMONTHDAY, TIME_NOSECONDS,
};
use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows_sys::Win32::System::Time::{
    DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation,
    SystemTimeToTzSpecificLocalTimeEx, TzSpecificLocalTimeToSystemTimeEx,
};

#[derive(Clone, Copy, Debug)]
pub(super) struct Error;

pub(super) struct Clock {
    pub now: DateTime,
    pub zone: String,
}

#[derive(Clone, Copy)]
enum Format {
    Date,
    Short,
    Time,
    Weekday,
    /// The full weekday name ("Monday").
    FullWeekday,
    /// The locale's month-and-day form (`DATE_MONTHDAY`).
    MonthDay,
    /// The abbreviated month name ("Sep").
    MonthAbbreviation,
    /// The locale's month-and-year form (`DATE_YEARMONTH`).
    MonthYear,
}

fn system_time(value: DateTime) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: value.date.year,
        wMonth: u16::from(value.date.month),
        wDayOfWeek: 0,
        wDay: u16::from(value.date.day),
        wHour: u16::from(value.hour),
        wMinute: u16::from(value.minute),
        wSecond: u16::from(value.second),
        wMilliseconds: 0,
    }
}

fn from_system(time: &SYSTEMTIME) -> Result<DateTime, Error> {
    let date = Date::new(
        time.wYear,
        u8::try_from(time.wMonth).map_err(|_| Error)?,
        u8::try_from(time.wDay).map_err(|_| Error)?,
    )
    .ok_or(Error)?;
    let value = DateTime {
        date,
        hour: u8::try_from(time.wHour).map_err(|_| Error)?,
        minute: u8::try_from(time.wMinute).map_err(|_| Error)?,
        second: u8::try_from(time.wSecond).map_err(|_| Error)?,
    };
    if value.is_valid() {
        Ok(value)
    } else {
        Err(Error)
    }
}

/// The golden render tests' locale name (NUL-terminated) and time zone:
/// they render as `nb-NO` in Central European time on any machine. Null
/// reads the user's settings. Test builds only; release and the apps read
/// the user's settings.
#[cfg(test)]
pub(super) static TEST_LOCALE: core::sync::atomic::AtomicPtr<u16> =
    core::sync::atomic::AtomicPtr::new(ptr::null_mut());
#[cfg(test)]
pub(super) static TEST_ZONE: core::sync::atomic::AtomicPtr<Zone> =
    core::sync::atomic::AtomicPtr::new(ptr::null_mut());

/// The locale for regional formats: null is the user's.
pub(super) fn user_locale() -> *const u16 {
    #[cfg(test)]
    {
        TEST_LOCALE
            .load(core::sync::atomic::Ordering::Relaxed)
            .cast_const()
    }
    #[cfg(not(test))]
    {
        ptr::null()
    }
}

fn zone_information() -> Result<DYNAMIC_TIME_ZONE_INFORMATION, Error> {
    #[cfg(test)]
    {
        let zone = TEST_ZONE.load(core::sync::atomic::Ordering::Relaxed);
        if !zone.is_null() {
            // SAFETY: The tests store a leaked, never-freed zone.
            return Ok(unsafe { *zone });
        }
    }
    let mut information = DYNAMIC_TIME_ZONE_INFORMATION::default();
    // SAFETY: The system fills the correctly sized, writable structure.
    if unsafe { GetDynamicTimeZoneInformation(&raw mut information) } == u32::MAX {
        return Err(Error);
    }
    Ok(information)
}

/// A Windows time zone with its daylight-saving rules.
pub(super) type Zone = DYNAMIC_TIME_ZONE_INFORMATION;

/// The current Windows time zone.
pub(super) fn current_zone() -> Result<Zone, Error> {
    zone_information()
}

/// The UTC bounds of the local days `first..first + days`: each bound is a
/// local midnight converted with the daylight-saving rules of its own date,
/// so a window across a transition is 23 or 25 hours longer or shorter.
pub(super) fn local_days_utc(
    zone: &Zone,
    first: Date,
    days: i32,
) -> Result<(DateTime, DateTime), Error> {
    let midnight = |date| {
        to_utc_in(
            zone,
            DateTime {
                date,
                hour: 0,
                minute: 0,
                second: 0,
            },
        )
    };
    let last = first.add_days(days).ok_or(Error)?;
    Ok((midnight(first)?, midnight(last)?))
}

/// Converts a local time in `zone` to UTC, with the rules of that date.
pub(super) fn to_utc_in(zone: &Zone, local: DateTime) -> Result<DateTime, Error> {
    let information = *zone;
    let mut utc = SYSTEMTIME::default();
    let local = system_time(local);
    // SAFETY: All three structures are valid for the duration of the call.
    if unsafe {
        TzSpecificLocalTimeToSystemTimeEx(&raw const information, &raw const local, &raw mut utc)
    } == 0
    {
        return Err(Error);
    }
    from_system(&utc)
}

/// Converts a UTC time to the current Windows time zone.
pub(super) fn to_local(utc: DateTime) -> Option<DateTime> {
    to_local_in(&zone_information().ok()?, utc)
}

/// Converts a UTC time to `zone`, with the rules of that date.
pub(super) fn to_local_in(zone: &Zone, utc: DateTime) -> Option<DateTime> {
    let information = *zone;
    let mut local = SYSTEMTIME::default();
    let utc = system_time(utc);
    // SAFETY: All three structures are valid for the duration of the call.
    if unsafe {
        SystemTimeToTzSpecificLocalTimeEx(&raw const information, &raw const utc, &raw mut local)
    } == 0
    {
        return None;
    }
    from_system(&local).ok()
}

/// A named Windows time zone (`TimeZoneKeyName`): for tests that must not
/// depend on the machine's zone, and for People's work-hours line (a name
/// from Graph, matched only against the zones this PC knows).
#[cfg(any(test, feature = "people"))]
pub(super) fn named_zone(key: &str) -> Option<Zone> {
    use windows_sys::Win32::System::Time::EnumDynamicTimeZoneInformation;
    // Windows zone key names are ASCII; anything else matches no zone.
    if key.is_empty() || !key.is_ascii() {
        return None;
    }
    let wanted: alloc::vec::Vec<u16> = key.encode_utf16().collect();
    for index in 0..1000 {
        let mut zone = Zone::default();
        // SAFETY: The system fills the correctly sized, writable structure.
        if unsafe { EnumDynamicTimeZoneInformation(index, &raw mut zone) } != 0 {
            return None;
        }
        let name = &zone.TimeZoneKeyName;
        let end = name
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(name.len());
        if name[..end] == wanted[..] {
            return Some(zone);
        }
    }
    None
}

/// Minutes `zone` is ahead of UTC at `utc` (negative when behind).
#[cfg(feature = "people")]
pub(super) fn offset_minutes(zone: &Zone, utc: DateTime) -> Option<i64> {
    let local = to_local_in(zone, utc)?;
    Some((local.seconds() - utc.seconds()) / 60)
}

/// A fixed UTC instant (seconds) for the golden render tests; zero reads
/// the system clock. Debug and test builds only: release reads the system.
#[cfg(any(debug_assertions, test))]
pub(super) static FIXED_NOW: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(0);

#[cfg(any(debug_assertions, test))]
fn fixed_now() -> Option<DateTime> {
    match FIXED_NOW.load(core::sync::atomic::Ordering::Relaxed) {
        0 => None,
        seconds => DateTime::from_seconds(seconds),
    }
}

/// The current UTC time, for the shared throttle.
pub(super) fn utc_now() -> Result<DateTime, Error> {
    #[cfg(any(debug_assertions, test))]
    if let Some(fixed) = fixed_now() {
        return Ok(fixed);
    }
    let mut time = SYSTEMTIME::default();
    // SAFETY: The system fills this writable SYSTEMTIME with UTC clock data.
    unsafe { GetSystemTime(&raw mut time) };
    from_system(&time)
}

/// Round up fractional seconds so a relative server wait never expires early.
pub(super) fn utc_now_ceil() -> Result<DateTime, Error> {
    #[cfg(any(debug_assertions, test))]
    if let Some(fixed) = fixed_now() {
        return Ok(fixed);
    }
    let mut time = SYSTEMTIME::default();
    // SAFETY: The system fills this writable SYSTEMTIME with UTC clock data.
    unsafe { GetSystemTime(&raw mut time) };
    let now = from_system(&time)?;
    Ok(if time.wMilliseconds == 0 {
        now
    } else {
        now.saturating_add(1)
    })
}

pub(super) fn clock() -> Result<Clock, Error> {
    let mut time = SYSTEMTIME::default();
    // SAFETY: The system fills this writable SYSTEMTIME with local clock data.
    unsafe { GetLocalTime(&raw mut time) };
    // Release keeps the original order; debug builds may use a fixed clock.
    #[cfg(not(any(debug_assertions, test)))]
    let now = from_system(&time)?;
    let information = zone_information()?;
    #[cfg(any(debug_assertions, test))]
    let now = match fixed_now() {
        Some(fixed) => to_local_in(&information, fixed).ok_or(Error)?,
        None => from_system(&time)?,
    };
    let key = &information.TimeZoneKeyName;
    let end = key
        .iter()
        .position(|character| *character == 0)
        .ok_or(Error)?;
    if end == 0 {
        return Err(Error);
    }
    let zone = super::utf::utf8(key.get(..end).ok_or(Error)?, true).ok_or(Error)?;
    Ok(Clock { now, zone })
}

pub(super) fn date(value: Date) -> Result<String, Error> {
    format(
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::Date,
    )
}

/// A short date in the user's regional format, for secondary lines.
#[allow(dead_code, reason = "Used by the Files and People rows once wired")]
pub(super) fn short_date(value: Date) -> Result<String, Error> {
    format(
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::Short,
    )
}

pub(super) fn weekday(value: Date) -> Result<String, Error> {
    format(
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::Weekday,
    )
}

/// A local fetch timestamp. Older dates must not look like today's refresh.
pub(super) fn fetched(value: DateTime) -> Result<String, Error> {
    let mut text = value.date.iso();
    text.push(' ');
    text.push_str(&time(value)?);
    Ok(text)
}

pub(super) fn time(value: DateTime) -> Result<String, Error> {
    format(value, Format::Time)
}

#[cfg_attr(
    not(any(feature = "files", feature = "calendar")),
    allow(dead_code, reason = "Files' relative times, Calendar's heading")
)]
pub(super) fn full_weekday(value: Date) -> Result<String, Error> {
    format(
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::FullWeekday,
    )
}

pub(super) fn month_day(value: Date) -> Result<String, Error> {
    format(
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::MonthDay,
    )
}

/// The abbreviated month name, for a date tile.
#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Calendar's date tiles and month grid")
)]
pub(super) fn month_abbreviation(value: Date) -> Result<String, Error> {
    format(
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::MonthAbbreviation,
    )
}

/// The month and year ("September 2026"), for the month grid.
#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Calendar's date tiles and month grid")
)]
pub(super) fn month_year(value: Date) -> Result<String, Error> {
    format(
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::MonthYear,
    )
}

/// The user's first day of the week, from 0 for Monday to 6 for Sunday
/// (`LOCALE_IFIRSTDAYOFWEEK`); Monday if the locale cannot say.
#[cfg_attr(
    not(feature = "calendar"),
    allow(dead_code, reason = "Calendar's date tiles and month grid")
)]
pub(super) fn first_weekday() -> u8 {
    let mut buffer = [0_u16; 4];
    // SAFETY: The buffer is writable for its stated length; the locale is
    // the user default (null) or NUL-terminated.
    let length = unsafe {
        GetLocaleInfoEx(
            user_locale(),
            LOCALE_IFIRSTDAYOFWEEK,
            buffer.as_mut_ptr(),
            i32::try_from(buffer.len()).unwrap_or(0),
        )
    };
    match (length, buffer[0]) {
        (2, digit @ 0x30..=0x36) => u8::try_from(digit - 0x30).unwrap_or(0),
        _ => 0,
    }
}

/// Formats a long date for an explicit locale name, such as `nb-NO`.
#[cfg(test)]
pub(super) fn date_in(locale: &str, value: Date) -> Result<String, Error> {
    let mut name: alloc::vec::Vec<u16> = locale.encode_utf16().collect();
    name.push(0);
    format_in(
        name.as_ptr(),
        DateTime {
            date: value,
            hour: 0,
            minute: 0,
            second: 0,
        },
        Format::Date,
    )
}

/// Dates and times follow the user's regional format (the user default
/// locale), independent of the display language used for UI strings.
fn format(value: DateTime, kind: Format) -> Result<String, Error> {
    format_in(user_locale(), value, kind)
}

/// `locale` is a NUL-terminated locale name, or null for the user default.
#[inline(never)]
fn format_in(locale: *const u16, value: DateTime, kind: Format) -> Result<String, Error> {
    let value = system_time(value);
    let mut buffer = [0_u16; 128];
    let mut month_day_pattern = [0_u16; 64];
    if matches!(kind, Format::MonthDay) {
        // SAFETY: The pattern buffer is writable for its stated length; the
        // locale is null (user default) or NUL-terminated.
        let length = unsafe {
            GetLocaleInfoEx(
                locale,
                LOCALE_SMONTHDAY,
                month_day_pattern.as_mut_ptr(),
                i32::try_from(month_day_pattern.len()).map_err(|_| Error)?,
            )
        };
        if length <= 1 {
            return Err(Error);
        }
    }
    // SAFETY: The locale, input, bounded output and optional NUL-terminated
    // weekday format are valid for the duration of the call.
    let length = unsafe {
        if matches!(kind, Format::Time) {
            GetTimeFormatEx(
                locale,
                TIME_NOSECONDS,
                &raw const value,
                ptr::null(),
                buffer.as_mut_ptr(),
                i32::try_from(buffer.len()).map_err(|_| Error)?,
            )
        } else {
            GetDateFormatEx(
                locale,
                match kind {
                    Format::Date => DATE_LONGDATE,
                    Format::Short => DATE_SHORTDATE,
                    // DATE_YEARMONTH.
                    Format::MonthYear => 0x8,
                    Format::Time
                    | Format::Weekday
                    | Format::FullWeekday
                    | Format::MonthDay
                    | Format::MonthAbbreviation => 0,
                },
                &raw const value,
                match kind {
                    Format::Weekday => windows_sys::w!("ddd"),
                    Format::FullWeekday => windows_sys::w!("dddd"),
                    Format::MonthAbbreviation => windows_sys::w!("MMM"),
                    // The locale's month-day pattern; DATE_MONTHDAY needs a
                    // Windows 10 manifest, which test executables lack.
                    Format::MonthDay => month_day_pattern.as_ptr(),
                    _ => ptr::null(),
                },
                buffer.as_mut_ptr(),
                i32::try_from(buffer.len()).map_err(|_| Error)?,
                ptr::null(),
            )
        }
    };
    let length = usize::try_from(length).map_err(|_| Error)?;
    if length == 0 || length > buffer.len() {
        return Err(Error);
    }
    super::utf::utf8(buffer.get(..length - 1).ok_or(Error)?, true).ok_or(Error)
}
