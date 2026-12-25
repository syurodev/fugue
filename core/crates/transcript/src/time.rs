//! The times of the projection: stored RFC 3339 stamps in, clock labels in the host's zone out. An
//! unknown time is `None`.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The host's time zone, as the offset it has at an instant.
pub trait Zone: Send + Sync {
    /// Seconds east of UTC.
    fn offset_seconds(&self, at: SystemTime) -> i32;
}

const DAY: i64 = 86_400;

/// Seconds since 1970 and the nanoseconds past that second.
fn unix(at: SystemTime) -> (i64, u32) {
    match at.duration_since(UNIX_EPOCH) {
        Ok(since) => (i64::try_from(since.as_secs()).unwrap_or(i64::MAX), since.subsec_nanos()),
        Err(error) => {
            let before = error.duration();
            let secs = i64::try_from(before.as_secs()).unwrap_or(i64::MAX);
            match before.subsec_nanos() {
                0 => (-secs, 0),
                nanos => (-secs - 1, 1_000_000_000 - nanos),
            }
        }
    }
}

/// Milliseconds since 1970, rounded down.
pub(crate) fn unix_millis(at: SystemTime) -> i64 {
    let (secs, nanos) = unix(at);
    secs.saturating_mul(1000).saturating_add(i64::from(nanos / 1_000_000))
}

/// The whole milliseconds from `start` to `end`; 0 when `end` is not after `start`.
pub(crate) fn millis_between(start: SystemTime, end: SystemTime) -> i64 {
    end.duration_since(start).map_or(0, |gap| i64::try_from(gap.as_millis()).unwrap_or(i64::MAX))
}

/// Days since 1970-01-01 as a proleptic Gregorian `(year, month, day)`.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// The clock time (`14:32`) and the date and time (`Dec 6, 2026, 14:32`) of an instant in `zone`
/// (UTC when none); both empty for an unknown time.
pub(crate) fn labels(at: Option<SystemTime>, zone: Option<&dyn Zone>) -> (String, String) {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some(at) = at else { return Default::default() };
    let offset = zone.map_or(0, |zone| i64::from(zone.offset_seconds(at)));
    let local = unix(at).0.saturating_add(offset);
    let (year, month, day) = civil(local.div_euclid(DAY));
    let of_day = local.rem_euclid(DAY);
    let clock = format!("{:02}:{:02}", of_day / 3600, of_day % 3600 / 60);
    let name = usize::try_from(month - 1).ok().and_then(|i| MONTHS.get(i)).copied().unwrap_or("");
    let full = format!("{name} {day}, {year:04}, {clock}");
    (clock, full)
}

fn digits(text: &[u8]) -> Option<i64> {
    text.iter().try_fold(0i64, |n, &b| b.is_ascii_digit().then(|| n * 10 + i64::from(b - b'0')))
}

/// `+07:00`, `-03:30` or `Z` as seconds east of UTC.
fn offset(text: &[u8]) -> Option<i64> {
    match text {
        b"Z" => Some(0),
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let (hours, minutes) = (digits(&[*h1, *h2])?, digits(&[*m1, *m2])?);
            let seconds = (hours <= 23 && minutes <= 59).then_some(hours * 3600 + minutes * 60)?;
            Some(if *sign == b'-' { -seconds } else { seconds })
        }
        _ => None,
    }
}

/// A stored RFC 3339 timestamp; `None` for an unreadable one and for the zero time of the Go host
/// (the first instant of year 1), which the projection treats as unknown.
pub fn parse_row_time(text: &str) -> Option<SystemTime> {
    let bytes = text.as_bytes();
    let field = |from: usize, to: usize| bytes.get(from..to).and_then(digits);
    let marks = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];
    if marks.iter().any(|&(at, mark)| bytes.get(at) != Some(&mark)) {
        return None;
    }
    let (year, month, day) = (field(0, 4)?, field(5, 7)?, field(8, 10)?);
    let (hour, minute, second) = (field(11, 13)?, field(14, 16)?, field(17, 19)?);
    let days = days_from_civil(year, month, day);
    if civil(days) != (year, month, day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut rest = bytes.get(19..)?;
    let mut nanos = 0u32;
    if let Some((b'.' | b',', fraction)) = rest.split_first() {
        let length = fraction.iter().take_while(|b| b.is_ascii_digit()).count();
        if length == 0 {
            return None;
        }
        let mut scale = 100_000_000;
        for &digit in fraction.iter().take(length.min(9)) {
            nanos += u32::from(digit - b'0') * scale;
            scale /= 10;
        }
        rest = fraction.get(length..)?;
    }
    let secs = days * DAY + hour * 3600 + minute * 60 + second - offset(rest)?;
    if nanos == 0 && secs == days_from_civil(1, 1, 1) * DAY {
        return None;
    }
    let whole = Duration::from_secs(secs.unsigned_abs());
    let base = if secs < 0 { UNIX_EPOCH.checked_sub(whole) } else { UNIX_EPOCH.checked_add(whole) };
    base?.checked_add(Duration::from_nanos(u64::from(nanos)))
}
