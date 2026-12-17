//! "How long ago" for the sidebar, as `formatAge` in the Electron renderer: `now`, `5m`, `2h`, `3d`.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch of an RFC 3339 instant such as `2026-12-17T10:11:12.5Z` or with a
/// numeric offset; `None` for anything else.
fn parse_rfc3339(text: &str) -> Option<i64> {
    let (date, rest) = text.split_once(['T', 't', ' '])?;
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    let clock_end = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
    let (clock, zone) = rest.split_at(clock_end);
    let mut c = clock.splitn(3, ':');
    let hour: i64 = c.next()?.parse().ok()?;
    let minute: i64 = c.next()?.parse().ok()?;
    let second: i64 = c.next().and_then(|s| s.split('.').next()).and_then(|s| s.parse().ok()).unwrap_or(0);
    let offset = match zone.as_bytes().first() {
        Some(b'+') | Some(b'-') => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let (h, m) = zone[1..].split_once(':')?;
            let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
            if !(0..=99).contains(&h) || !(0..=99).contains(&m) {
                return None;
            }
            sign * (h * 3600 + m * 60)
        }
        _ => 0,
    };
    // Host-supplied text: every field is bounded, so the arithmetic below cannot overflow.
    let bounded = (0..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..=60).contains(&second)
        && (-100_000..=100_000).contains(&offset);
    if !bounded {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm), valid for the whole proleptic Gregorian calendar.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second - offset)
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

/// The age of `instant` at `now`; empty when the instant cannot be read.
pub fn age_of(instant: &str, now: i64) -> String {
    let Some(then) = parse_rfc3339(instant) else { return String::new() };
    let age = now.saturating_sub(then);
    match age {
        a if a < 60 => "now".into(),
        a if a < 3_600 => format!("{}m", a / 60),
        a if a < 86_400 => format!("{}h", a / 3_600),
        a => format!("{}d", a / 86_400),
    }
}

/// Sort key: newest activity first, an unreadable time last.
pub fn instant_key(instant: &str) -> i64 {
    parse_rfc3339(instant).unwrap_or(i64::MIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_timestamps_are_unknown_not_a_panic() {
        for bad in [
            "99999999999999999-01-01T00:00:00Z",
            "2026-12-17T99999999999999999:00:00Z",
            "2026-12-17T10:11:12+99999999999999999:00",
            "2026-12-17T10:11:12+99999999999999999999999:00",
            "2026-13-01T00:00:00Z",
            "2026-12-17T24:00:00Z",
            "-5-12-17T00:00:00Z",
        ] {
            assert_eq!(age_of(bad, 0), "", "{bad}");
            assert_eq!(instant_key(bad), i64::MIN, "{bad}");
        }
        assert_eq!(age_of("2026-12-17T10:11:12.5Z", parse_rfc3339("2026-12-17T10:11:12Z").unwrap() + 7200), "2h");
    }
}
