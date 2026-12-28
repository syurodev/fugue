//! Wall-clock time for the accounts presentation: now, RFC 3339 parsing and the local `HH:MM` the Electron
//! pane shows (`formatLocalHHMM`). The presentation helpers take a `Clock` instead of reading the time, so
//! their tests state the instant and the zone.

use chrono::{DateTime, FixedOffset, Local, TimeZone as _, Utc};

#[derive(Clone, Copy, Debug)]
pub struct Clock {
    /// Milliseconds since the Unix epoch.
    pub now_ms: i64,
    /// The zone `HH:MM` is shown in, in seconds east of UTC; `None` is the machine's local zone.
    pub utc_offset_secs: Option<i32>,
}

impl Clock {
    pub fn system() -> Self {
        Self { now_ms: Utc::now().timestamp_millis(), utc_offset_secs: None }
    }

    /// A fixed instant in UTC, for tests.
    pub fn at(now_ms: i64) -> Self {
        Self { now_ms, utc_offset_secs: Some(0) }
    }

    /// `HH:MM` of an instant in the clock's zone.
    pub fn hhmm(&self, epoch_ms: i64) -> String {
        match self.utc_offset_secs.and_then(FixedOffset::east_opt) {
            Some(zone) => zone.timestamp_millis_opt(epoch_ms).single().map(|t| t.format("%H:%M").to_string()),
            None => Local.timestamp_millis_opt(epoch_ms).single().map(|t| t.format("%H:%M").to_string()),
        }
        .unwrap_or_default()
    }
}

/// Milliseconds since the epoch of an RFC 3339 timestamp; `None` when it is empty or does not parse.
pub fn parse_rfc3339_ms(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value).ok().map(|t| t.timestamp_millis())
}

/// The RFC 3339 form of an instant, for the demo's made-up times.
pub(crate) fn rfc3339(epoch_ms: i64) -> String {
    Utc.timestamp_millis_opt(epoch_ms).single().map(|t| t.to_rfc3339()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc3339_and_rejects_the_rest() {
        assert_eq!(parse_rfc3339_ms("2026-12-02T10:10:00Z"), Some(1_796_206_200_000));
        assert_eq!(parse_rfc3339_ms("2026-12-02T10:10:00+07:00"), Some(1_796_206_200_000 - 7 * 3_600_000));
        assert_eq!(parse_rfc3339_ms(""), None);
        assert_eq!(parse_rfc3339_ms("yesterday"), None);
    }

    #[test]
    fn hhmm_follows_the_clock_zone() {
        let at = parse_rfc3339_ms("2026-12-02T12:25:00Z").unwrap_or_default();
        assert_eq!(Clock::at(0).hhmm(at), "12:25");
        assert_eq!(Clock { now_ms: 0, utc_offset_secs: Some(7 * 3600) }.hhmm(at), "19:25");
    }
}
