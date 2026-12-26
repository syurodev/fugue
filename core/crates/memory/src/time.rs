//! An instant as the exchange file and the Host API carry it: seconds and nanoseconds since 1970,
//! read and written as Go's `time.RFC3339Nano` does.

use std::time::{SystemTime, UNIX_EPOCH};

/// An instant in UTC.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time {
    /// Whole seconds since the epoch; negative before it.
    pub secs: i64,
    /// Nanoseconds after `secs`, below one second.
    pub nanos: u32,
}

impl Time {
    /// The instant `millis` milliseconds after the epoch.
    pub fn from_millis(millis: i64) -> Self {
        Self { secs: millis.div_euclid(1_000), nanos: (millis.rem_euclid(1_000) as u32) * 1_000_000 }
    }

    /// The reading of a clock. A time before 1970 is 1970.
    pub fn from_system(time: SystemTime) -> Self {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        Self { secs: i64::try_from(since.as_secs()).unwrap_or(i64::MAX), nanos: since.subsec_nanos() }
    }

    /// Milliseconds since the epoch, rounded down.
    pub fn millis(self) -> i64 {
        self.secs.saturating_mul(1_000).saturating_add(i64::from(self.nanos / 1_000_000))
    }

    /// The RFC 3339 form in UTC, without trailing zeros in the fraction.
    pub fn rfc3339(self) -> String {
        fugue_platform::clock::rfc3339(self.secs, self.nanos)
    }

    /// `text` as an RFC 3339 time with a `Z` or a `±hh:mm` offset.
    pub fn parse_rfc3339(text: &str) -> Option<Self> {
        let mut at = Cursor(text.as_bytes());
        let year = at.number(4, 4)?;
        at.literal(b'-')?;
        let month = at.number(2, 2)?;
        at.literal(b'-')?;
        let day = at.number(2, 2)?;
        at.literal(b'T')?;
        let hour = at.number(1, 2)?;
        at.literal(b':')?;
        let minute = at.number(2, 2)?;
        at.literal(b':')?;
        let second = at.number(2, 2)?;
        let nanos = at.fraction();
        let offset = at.offset()?;
        if !at.0.is_empty() || !valid_date(year, month, day) || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let secs = days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 + second - offset;
        Some(Self { secs, nanos })
    }
}

/// The unread bytes of a time.
pub(crate) struct Cursor<'a>(pub(crate) &'a [u8]);

impl Cursor<'_> {
    pub(crate) fn number(&mut self, least: usize, most: usize) -> Option<i64> {
        let digits = self.0.iter().take(most).take_while(|byte| byte.is_ascii_digit()).count();
        if digits < least {
            return None;
        }
        let (number, rest) = self.0.split_at(digits);
        self.0 = rest;
        Some(number.iter().fold(0, |sum, byte| sum * 10 + i64::from(byte - b'0')))
    }

    pub(crate) fn literal(&mut self, byte: u8) -> Option<()> {
        self.0 = self.0.strip_prefix(&[byte])?;
        Some(())
    }

    /// A fraction of a second, if one follows. Digits past the ninth are dropped, as Go does.
    pub(crate) fn fraction(&mut self) -> u32 {
        let [b'.' | b',', first, ..] = self.0 else { return 0 };
        if !first.is_ascii_digit() {
            return 0;
        }
        self.0 = &self.0[1..];
        let (mut nanos, mut scale) = (0, 100_000_000);
        while let [digit @ b'0'..=b'9', rest @ ..] = self.0 {
            nanos += u32::from(digit - b'0') * scale;
            scale /= 10;
            self.0 = rest;
        }
        nanos
    }

    /// `Z` or `±hh:mm`, as seconds east of UTC.
    pub(crate) fn offset(&mut self) -> Option<i64> {
        if self.literal(b'Z').is_some() {
            return Some(0);
        }
        let sign = if self.literal(b'+').is_some() {
            1
        } else {
            self.literal(b'-')?;
            -1
        };
        let hours = self.number(2, 2)?;
        self.literal(b':')?;
        let minutes = self.number(2, 2)?;
        (hours <= 24 && minutes <= 60).then_some(sign * (hours * 3_600 + minutes * 60))
    }
}

pub(crate) fn valid_date(year: i64, month: i64, day: i64) -> bool {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// The days since 1970-01-01 of a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}
