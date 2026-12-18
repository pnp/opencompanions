#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Date {
    #[must_use]
    #[inline(never)]
    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        (year > 0 && year <= 9999 && day > 0 && day <= days).then_some(Self { year, month, day })
    }

    #[must_use]
    #[inline(never)]
    pub fn next(self) -> Option<Self> {
        if let Some(next) = Self::new(self.year, self.month, self.day.saturating_add(1)) {
            return Some(next);
        }
        if self.month < 12 {
            Self::new(self.year, self.month + 1, 1)
        } else {
            Self::new(self.year.checked_add(1)?, 1, 1)
        }
    }

    #[must_use]
    #[inline(never)]
    pub fn previous(self) -> Option<Self> {
        if self.day > 1 {
            return Self::new(self.year, self.month, self.day - 1);
        }
        let (year, month) = if self.month > 1 {
            (self.year, self.month - 1)
        } else {
            (self.year.checked_sub(1)?, 12)
        };
        (28..=31).rev().find_map(|day| Self::new(year, month, day))
    }

    /// Days since 1970-01-01 in the proleptic Gregorian calendar.
    #[must_use]
    pub fn days(self) -> i32 {
        let month = i32::from(self.month);
        let year = i32::from(self.year) - i32::from(month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year - era * 400;
        let day_of_year =
            (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i32::from(self.day) - 1;
        let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
        era * 146_097 + day_of_era - 719_468
    }

    /// The date `days` after 1970-01-01, within years 1 to 9999.
    #[must_use]
    pub fn from_days(days: i32) -> Option<Self> {
        let shifted = days.checked_add(719_468)?;
        let era = shifted.div_euclid(146_097);
        let day_of_era = shifted - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + i32::from(month <= 2);
        Self::new(
            u16::try_from(year).ok()?,
            u8::try_from(month).ok()?,
            u8::try_from(day).ok()?,
        )
    }

    /// The day of the week, from 0 for Monday to 6 for Sunday.
    #[must_use]
    pub fn weekday(self) -> u8 {
        // 1970-01-01 was a Thursday.
        u8::try_from((self.days() + 3).rem_euclid(7)).unwrap_or_default()
    }

    /// The Monday that starts this date's week.
    #[must_use]
    pub fn monday(self) -> Option<Self> {
        Self::from_days(self.days() - i32::from(self.weekday()))
    }

    #[must_use]
    pub fn add_days(self, days: i32) -> Option<Self> {
        Self::from_days(self.days().checked_add(days)?)
    }

    #[must_use]
    pub fn iso(self) -> String {
        let mut result = String::with_capacity(10);
        push_decimal(&mut result, usize::from(self.year), 4);
        result.push('-');
        push_decimal(&mut result, usize::from(self.month), 2);
        result.push('-');
        push_decimal(&mut result, usize::from(self.day), 2);
        result
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct DateTime {
    pub date: Date,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    #[must_use]
    pub fn is_valid(self) -> bool {
        Date::new(self.date.year, self.date.month, self.date.day) == Some(self.date)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }

    /// Seconds since 1970-01-01T00:00:00 on the same clock.
    #[must_use]
    pub fn seconds(self) -> i64 {
        i64::from(self.date.days()) * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    /// The time `seconds` after 1970-01-01T00:00:00, within years 1 to 9999.
    #[must_use]
    pub fn from_seconds(seconds: i64) -> Option<Self> {
        let date = Date::from_days(i32::try_from(seconds.div_euclid(86_400)).ok()?)?;
        let rest = seconds.rem_euclid(86_400);
        Some(Self {
            date,
            hour: u8::try_from(rest / 3600).ok()?,
            minute: u8::try_from(rest % 3600 / 60).ok()?,
            second: u8::try_from(rest % 60).ok()?,
        })
    }

    /// This time plus `seconds`, saturating at the end of year 9999.
    #[must_use]
    pub fn saturating_add(self, seconds: u64) -> Self {
        let last = Self {
            date: Date {
                year: 9999,
                month: 12,
                day: 31,
            },
            hour: 23,
            minute: 59,
            second: 59,
        };
        i64::try_from(seconds)
            .ok()
            .and_then(|seconds| self.seconds().checked_add(seconds))
            .and_then(Self::from_seconds)
            .unwrap_or(last)
    }

    /// Formats as `YYYY-MM-DDTHH:MM:SS`, the form `parse` accepts.
    #[must_use]
    pub fn iso(self) -> String {
        let mut result = self.date.iso();
        for (separator, value) in [('T', self.hour), (':', self.minute), (':', self.second)] {
            result.push(separator);
            push_decimal(&mut result, usize::from(value), 2);
        }
        result
    }

    /// Parses `YYYY-MM-DDTHH:MM:SS` with optional fractional seconds.
    ///
    /// # Errors
    ///
    /// Rejects any other form and invalid dates or times.
    pub fn parse(value: &str) -> Result<Self, Error> {
        let bytes = value.as_bytes();
        if bytes.len() < 19
            || bytes.get(4) != Some(&b'-')
            || bytes.get(7) != Some(&b'-')
            || bytes.get(10) != Some(&b'T')
            || bytes.get(13) != Some(&b':')
            || bytes.get(16) != Some(&b':')
        {
            return Err(Error::DateTime);
        }
        let number = |start: usize, end: usize| -> Result<u16, Error> {
            let digits = bytes.get(start..end).ok_or(Error::DateTime)?;
            let mut number = 0_u16;
            for byte in digits {
                if !byte.is_ascii_digit() {
                    return Err(Error::DateTime);
                }
                number = number * 10 + u16::from(byte - b'0');
            }
            Ok(number)
        };
        if bytes.len() > 19
            && (bytes.get(19) != Some(&b'.')
                || bytes.len() == 20
                || !bytes
                    .get(20..)
                    .is_some_and(|digits| digits.iter().all(u8::is_ascii_digit)))
        {
            return Err(Error::DateTime);
        }
        let date = Date::new(
            number(0, 4)?,
            u8::try_from(number(5, 7)?).map_err(|_| Error::DateTime)?,
            u8::try_from(number(8, 10)?).map_err(|_| Error::DateTime)?,
        )
        .ok_or(Error::DateTime)?;
        let hour = u8::try_from(number(11, 13)?).map_err(|_| Error::DateTime)?;
        let minute = u8::try_from(number(14, 16)?).map_err(|_| Error::DateTime)?;
        let second = u8::try_from(number(17, 19)?).map_err(|_| Error::DateTime)?;
        if hour > 23 || minute > 59 || second > 59 {
            return Err(Error::DateTime);
        }
        Ok(Self {
            date,
            hour,
            minute,
            second,
        })
    }
}
use super::Error;
use crate::text::push_decimal;
use alloc::string::String;
