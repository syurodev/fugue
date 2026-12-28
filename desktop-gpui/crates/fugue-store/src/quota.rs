//! Quota window labels, grouping, tones and tooltips, ported from `accountsHelpers.ts` (DA-E14, FUG-128), and which
//! windows the composer shows (FUG-682). Two modules draw them, so they stand here.

use fugue_hostlink::QuotaWindow;

use crate::accounts_model::{QUOTA_STATUS_ALLOWED_WARNING, QUOTA_STATUS_REJECTED};
use crate::age::{format_short_duration, format_window_reset, DAY_MS};
use crate::clock::{parse_rfc3339_ms, Clock};

pub const QUOTA_ROW_FALLBACK_LABEL: &str = "Limit";
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;

/// The colour of a quota bar, the most urgent last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BarTone {
    Default,
    Warning,
    Danger,
}

/// Reads a Go duration such as `168h0m0s`; `None` when the name is not one.
fn parse_go_duration_ms(name: &str) -> Option<i64> {
    let (mut rest, mut total, mut any) = (name, 0_i64, false);
    for (unit, ms) in [('h', HOUR_MS), ('m', MINUTE_MS), ('s', 1000)] {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(unit) {
            total += rest[..digits].parse::<i64>().ok()? * ms;
            rest = &rest[digits + 1..];
            any = true;
        }
    }
    (any && rest.is_empty()).then_some(total)
}

/// "5h", "7d", "30m" for the names the vendors use; any other name shows as sent.
pub fn short_window_label(name: &str) -> String {
    match name {
        "five_hour" => return "5h".to_owned(),
        "seven_day" => return "7d".to_owned(),
        _ => {}
    }
    let Some(ms) = parse_go_duration_ms(name).filter(|ms| *ms >= MINUTE_MS) else { return name.to_owned() };
    if ms >= DAY_MS {
        if ms % DAY_MS == 0 {
            format!("{}d", ms / DAY_MS)
        } else {
            format_short_duration(ms)
        }
    } else if ms >= HOUR_MS && ms % HOUR_MS == 0 {
        format!("{}h", ms / HOUR_MS)
    } else if ms < HOUR_MS && ms % MINUTE_MS == 0 {
        format!("{}m", ms / MINUTE_MS)
    } else {
        format_short_duration(ms)
    }
}

/// The row label: the vendor's own short label inside a group, else the label derived from the window name.
pub fn quota_row_label(win: &QuotaWindow) -> String {
    if win.group.is_empty() {
        short_window_label(&win.name)
    } else if win.label.is_empty() {
        QUOTA_ROW_FALLBACK_LABEL.to_owned()
    } else {
        win.label.clone()
    }
}

pub struct QuotaGroup<'a> {
    /// The vendor's group title; empty for a vendor that does not group.
    pub title: &'a str,
    pub windows: Vec<&'a QuotaWindow>,
}

/// Splits windows into their groups in the order the host sent them.
pub fn group_windows(windows: &[QuotaWindow]) -> Vec<QuotaGroup<'_>> {
    let mut groups: Vec<QuotaGroup<'_>> = Vec::new();
    for win in windows {
        match groups.iter_mut().find(|g| g.title == win.group) {
            Some(group) => group.windows.push(win),
            None => groups.push(QuotaGroup { title: &win.group, windows: vec![win] }),
        }
    }
    groups
}

/// A window warns from 70% and alarms from 85% (ui-kit §6.5); one the host warns about or rejects is never softer than
/// that.
pub fn window_tone(win: &QuotaWindow) -> BarTone {
    let used = clamp_unit(win.utilization);
    if win.status == QUOTA_STATUS_REJECTED || used >= 0.85 {
        BarTone::Danger
    } else if win.status == QUOTA_STATUS_ALLOWED_WARNING || used >= 0.7 {
        BarTone::Warning
    } else {
        BarTone::Default
    }
}

/// Whether the window ended since the host last heard of it: its share is then of a window that is over.
pub fn window_is_over(win: &QuotaWindow, now_ms: i64) -> bool {
    now_ms > 0 && parse_rfc3339_ms(&win.resets_at).is_some_and(|at| at <= now_ms)
}

/// When the first of the windows that still run starts again: until then nothing about them changes by itself.
pub fn next_reset_ms(windows: &[QuotaWindow], now_ms: i64) -> Option<i64> {
    windows.iter().filter_map(|w| parse_rfc3339_ms(&w.resets_at)).filter(|at| *at > now_ms).min()
}

/// The windows a short line names: the five hour and the weekly one, or every window of a vendor that has at most two.
/// With more, or in groups, it names none by rule and the caller shows only `fullest`.
pub fn headline_windows(windows: &[QuotaWindow]) -> Vec<&QuotaWindow> {
    if windows.iter().any(|w| !w.group.is_empty()) {
        return Vec::new();
    }
    let named: Vec<_> = ["5h", "7d"].iter().filter_map(|want| windows.iter().find(|w| short_window_label(&w.name) == *want)).collect();
    match (named.is_empty(), windows.len()) {
        (false, _) => named,
        (true, 1 | 2) => windows.iter().collect(),
        _ => Vec::new(),
    }
}

/// The running window that matters most: a rejected one, then the most urgent tone, then the largest share.
pub fn fullest(windows: &[QuotaWindow], now_ms: i64) -> Option<&QuotaWindow> {
    let rank = |w: &QuotaWindow| (w.status == QUOTA_STATUS_REJECTED, window_tone(w), clamp_unit(w.utilization));
    windows
        .iter()
        .filter(|w| !window_is_over(w, now_ms))
        // The first of equals, so the short window stands before the weekly one.
        .reduce(|best, w| if rank(w) > rank(best) { w } else { best })
}

pub(crate) fn clamp_unit(value: f64) -> f64 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// The right-hand text of a row: "42%", or "Limit" for a rejected window.
pub fn format_window_right_text(utilization: f64, status: &str) -> (String, bool) {
    if status == QUOTA_STATUS_REJECTED {
        return ("Limit".to_owned(), true);
    }
    (format!("{}%", (clamp_unit(utilization) * 100.0).round()), false)
}

/// The row tooltip: the reset time, and the team gate when the host reports one.
pub fn format_window_tooltip(resets_at: &str, quota_gate: f64, clock: &Clock) -> String {
    let reset = format_window_reset(resets_at, clock);
    let gate = clamp_unit(quota_gate);
    if gate > 0.0 {
        format!("{reset} · Teams stop at {}%", (gate * 100.0).round())
    } else {
        reset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(name: &str, group: &str, label: &str) -> QuotaWindow {
        QuotaWindow { name: name.into(), utilization: 0.5, group: group.into(), label: label.into(), ..QuotaWindow::default() }
    }

    #[test]
    fn shortens_window_names() {
        for (name, label) in [
            ("five_hour", "5h"),
            ("seven_day", "7d"),
            ("168h0m0s", "7d"),
            ("30m", "30m"),
            ("custom_vendor_window", "custom_vendor_window"),
            ("90m", "1h30m"),
            ("5h0m0s", "5h"),
            ("30s", "30s"),
        ] {
            assert_eq!(short_window_label(name), label, "{name}");
        }
    }

    #[test]
    fn the_next_reset_is_the_first_one_ahead() {
        let at = |resets_at: &str| QuotaWindow { resets_at: resets_at.into(), ..QuotaWindow::default() };
        let windows = [at("2026-12-05T00:00:00Z"), at("2026-12-02T12:00:00Z"), at("not a time")];
        let ms = |text| parse_rfc3339_ms(text).unwrap_or_default();
        assert_eq!(next_reset_ms(&windows, ms("2026-12-02T11:00:00Z")), Some(ms("2026-12-02T12:00:00Z")));
        assert_eq!(next_reset_ms(&windows, ms("2026-12-02T12:00:00Z")), Some(ms("2026-12-05T00:00:00Z")));
        assert_eq!(next_reset_ms(&windows, ms("2026-12-06T00:00:00Z")), None);
    }

    #[test]
    fn picks_tones_and_right_text_from_the_status() {
        let tone = |utilization, status: &str| window_tone(&QuotaWindow { utilization, status: status.into(), ..QuotaWindow::default() });
        assert_eq!([0.0, 0.69, 0.7, 0.84, 0.85].map(|used| tone(used, "allowed")), {
            use BarTone::{Danger, Default, Warning};
            [Default, Default, Warning, Warning, Danger]
        });
        assert_eq!(tone(0.1, "allowed_warning"), BarTone::Warning);
        assert_eq!(tone(0.9, "allowed_warning"), BarTone::Danger);
        assert_eq!(tone(0.1, "rejected"), BarTone::Danger);
        assert_eq!(format_window_right_text(0.42, "allowed"), ("42%".to_owned(), false));
        assert_eq!(format_window_right_text(1.0, "rejected"), ("Limit".to_owned(), true));
        assert_eq!(format_window_right_text(7.0, ""), ("100%".to_owned(), false));
    }

    #[test]
    fn a_short_line_names_the_five_hour_and_weekly_windows_only() {
        let names = |windows: &[QuotaWindow]| headline_windows(windows).iter().map(|w| w.name.clone()).collect::<Vec<_>>();
        let flat = [win("seven_day_opus", "", ""), win("seven_day", "", ""), win("five_hour", "", "")];
        assert_eq!(names(&flat), ["five_hour", "seven_day"]);
        assert_eq!(names(&[win("300m", "", ""), win("168h0m0s", "", "")]), ["300m", "168h0m0s"], "by length, as another vendor names them");
        assert_eq!(names(&[win("monthly", "", "")]), ["monthly"]);
        assert!(names(&[win("a", "", ""), win("b", "", ""), win("c", "", "")]).is_empty());
        assert!(names(&[win("g1", "Gemini Models", "5h"), win("g2", "Gemini Models", "7d")]).is_empty());
    }

    #[test]
    fn the_fullest_window_is_one_that_still_runs() {
        let at = |name: &str, utilization, resets_at: &str, status: &str| QuotaWindow {
            name: name.into(),
            utilization,
            resets_at: resets_at.into(),
            status: status.into(),
            ..QuotaWindow::default()
        };
        let now = parse_rfc3339_ms("2026-12-02T10:10:00Z").unwrap_or_default();
        let (over, later) = ("2026-12-02T10:00:00Z", "2026-12-04T10:00:00Z");
        let name = |windows: &[QuotaWindow]| fullest(windows, now).map(|w| w.name.clone());
        assert_eq!(name(&[at("a", 0.9, over, ""), at("b", 0.2, later, "")]).as_deref(), Some("b"));
        assert_eq!(name(&[at("a", 0.4, later, ""), at("b", 0.4, later, "")]).as_deref(), Some("a"));
        assert_eq!(name(&[at("a", 0.9, later, ""), at("b", 0.3, later, "rejected")]).as_deref(), Some("b"));
        assert_eq!(name(&[at("a", 0.6, later, ""), at("b", 0.4, later, "allowed_warning")]).as_deref(), Some("b"));
        assert_eq!(name(&[at("a", 0.9, over, "")]), None);
        assert!(!window_is_over(&at("a", 0.9, "", ""), now), "a window without a reset time stands");
    }

    #[test]
    fn the_tooltip_takes_the_team_gate_from_the_host() {
        let now = Clock::at(parse_rfc3339_ms("2026-12-02T10:10:00Z").unwrap_or_default());
        let custom = format_window_tooltip("2026-12-02T12:25:00Z", 0.7, &now);
        assert!(custom.contains("(in 2h15m)") && custom.contains("Teams stop at 70%") && !custom.contains("85%"));
        assert!(!format_window_tooltip("2026-12-02T12:25:00Z", 0.0, &now).contains("Teams stop"));
    }

    #[test]
    fn groups_in_host_order_and_labels_a_grouped_row_from_the_vendors_text() {
        let flat = [win("five_hour", "", ""), win("seven_day", "", "")];
        let groups = group_windows(&flat);
        assert_eq!((groups.len(), groups[0].title, groups[0].windows.len()), (1, "", 2));

        let grouped =
            [win("g1_b1", "Gemini Models", "7d"), win("g2_b1", "Claude and GPT models", "7d"), win("g1_b2", "Gemini Models", "5h")];
        let groups = group_windows(&grouped);
        let shape: Vec<_> = groups.iter().map(|g| (g.title, g.windows.iter().map(|w| w.name.as_str()).collect::<Vec<_>>())).collect();
        assert_eq!(shape, [("Gemini Models", vec!["g1_b1", "g1_b2"]), ("Claude and GPT models", vec!["g2_b1"])]);

        assert_eq!(quota_row_label(&win("g1_b2", "Gemini Models", "5h")), "5h");
        assert_eq!(quota_row_label(&win("g1_b3", "Gemini Models", "")), QUOTA_ROW_FALLBACK_LABEL);
        assert_eq!(quota_row_label(&win("five_hour", "", "")), "5h");
    }
}
