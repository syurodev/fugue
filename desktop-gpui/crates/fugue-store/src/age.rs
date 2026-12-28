//! Words for times and durations of an account and its quota windows, ported from `accountsHelpers.ts`: how long ago a check
//! was, how long a pause or a window reset is away, and the local `HH:MM` of an instant.

use crate::clock::{parse_rfc3339_ms, Clock};

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
pub(crate) const DAY_MS: i64 = 24 * HOUR_MS;

/// Words how long ago an RFC 3339 timestamp was: "just now", "2m ago", "3h ago", "2d ago". Empty when it is
/// empty or does not parse.
pub fn format_age(rfc3339: &str, now_ms: i64) -> String {
    let Some(then) = parse_rfc3339_ms(rfc3339) else { return String::new() };
    let diff = now_ms - then;
    if diff < MINUTE_MS {
        "just now".to_owned()
    } else if diff < HOUR_MS {
        format!("{}m ago", diff / MINUTE_MS)
    } else if diff < DAY_MS {
        format!("{}h ago", diff / HOUR_MS)
    } else {
        format!("{}d ago", diff / DAY_MS)
    }
}

/// A duration as "<1m", "35m", "1h35m" or "2d3h".
pub fn format_short_duration(duration_ms: i64) -> String {
    // Rounded to the nearest minute, halves up, as the Electron pane does.
    let rounded_mins = (duration_ms as f64 / MINUTE_MS as f64).round() as i64;
    if rounded_mins < 1 {
        return "<1m".to_owned();
    }
    let (hours, mins) = (rounded_mins / 60, rounded_mins % 60);
    if hours >= 24 {
        format!("{}d{}h", hours / 24, hours % 24)
    } else if hours > 0 {
        format!("{hours}h{mins}m")
    } else {
        format!("{mins}m")
    }
}

/// "Paused", "Paused · 1h35m" while the pause lasts, or "Paused · 11:45" once its time has passed.
pub fn format_paused_chip(paused_until: &str, clock: &Clock) -> String {
    let Some(until) = parse_rfc3339_ms(paused_until) else { return "Paused".to_owned() };
    let remaining = until - clock.now_ms;
    if clock.now_ms > 0 && remaining > 0 {
        format!("Paused · {}", format_short_duration(remaining))
    } else {
        format!("Paused · {}", clock.hhmm(until))
    }
}

/// When a quota window resets: "Resets 12:25 (in 2h15m)", "Reset passed (12:25)" or "Reset unknown".
pub fn format_window_reset(resets_at: &str, clock: &Clock) -> String {
    let Some(at) = parse_rfc3339_ms(resets_at) else { return "Reset unknown".to_owned() };
    let local = clock.hhmm(at);
    if clock.now_ms <= 0 {
        return format!("Resets {local}");
    }
    let remaining = at - clock.now_ms;
    if remaining > 0 {
        format!("Resets {local} (in {})", format_short_duration(remaining))
    } else {
        format!("Reset passed ({local})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Clock {
        Clock::at(parse_rfc3339_ms("2026-12-02T10:10:00Z").unwrap_or_default())
    }

    #[test]
    fn words_how_long_ago_a_check_was() {
        let ms = now().now_ms;
        assert_eq!(format_age("2026-12-02T10:09:45Z", ms), "just now");
        assert_eq!(format_age("2026-12-02T10:08:00Z", ms), "2m ago");
        assert_eq!(format_age("2026-12-02T07:10:00Z", ms), "3h ago");
        assert_eq!(format_age("2026-11-30T10:10:00Z", ms), "2d ago");
        assert_eq!(format_age("", ms), "");
        assert_eq!(format_age("soon", ms), "");
    }

    #[test]
    fn words_short_durations_and_pauses() {
        assert_eq!(format_short_duration(20_000), "<1m");
        assert_eq!(format_short_duration(35 * MINUTE_MS), "35m");
        assert_eq!(format_short_duration(95 * MINUTE_MS), "1h35m");
        assert_eq!(format_short_duration(51 * HOUR_MS), "2d3h");
        assert_eq!(format_paused_chip("2026-12-02T11:45:00Z", &now()), "Paused · 1h35m");
        assert_eq!(format_paused_chip("2026-12-02T09:45:00Z", &now()), "Paused · 09:45");
        assert_eq!(format_paused_chip("", &now()), "Paused");
    }

    #[test]
    fn words_when_a_window_resets() {
        assert_eq!(format_window_reset("2026-12-02T12:25:00Z", &now()), "Resets 12:25 (in 2h15m)");
        assert_eq!(format_window_reset("2026-12-02T09:00:00Z", &now()), "Reset passed (09:00)");
        assert_eq!(format_window_reset("", &now()), "Reset unknown");
    }
}
