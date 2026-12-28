//! The account's quota windows in the row under the composer's box (FUG-682): "5h 42%  7d 18%", so that the limits are
//! in sight without opening Accounts. It draws what the accounts store holds already and asks the host for nothing: the
//! vendor reports its windows with each turn. The chip stays quiet until a window warns; its panel has the bars and
//! when each window starts again.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{div, App, Context, Div, Entity, FontWeight, Hsla, SharedString};
use gpui_component::{h_flex, v_flex};

use fugue_store::{
    format_age, format_window_reset, format_window_right_text, fullest, headline_windows, next_reset_ms, quota_row_label, window_is_over,
    window_tone, Account, AccountsStore, BarTone, Clock, ComposerTarget, QuotaWindow, QUOTA_STATUS_ALLOWED_WARNING,
};
use ui_kit::{gauge, px, quiet_chip, tabular_figures, Level, Tokens, PANEL_INSET, PANEL_PAD, TEXT_BODY, TEXT_SM};

use crate::composer::Composer;
use crate::composer_panels::Kind;
use crate::composer_pills::{limits_room, Chips, LimitsRoom};
use crate::composer_status::face;

/// About how wide the chip is around its windows and one character of them (rounded up), and the space between two
/// windows and between a window's name and its share.
const CHIP_PAD_W: f32 = 12.0;
const CHAR_W: f32 = 7.5;
const WINDOW_GAP: f32 = 8.0;
const SHARE_GAP: f32 = 4.0;

const EDGE_Y: f32 = 8.0;
const HEAD_H: f32 = 26.0;
const ROW_H: f32 = 52.0;
const GROUP_H: f32 = 18.0;
const ROW_GAP: f32 = 10.0;
const LIST_MAX_H: f32 = 312.0;
/// The longest wait for a window's reset: a computer that slept meanwhile is not much later than this.
const WAIT_MAX_MS: i64 = 3_600_000;

/// What a window's share reads as: a window that is over says nothing about the one that runs now.
fn share(win: &QuotaWindow, now_ms: i64) -> String {
    if window_is_over(win, now_ms) {
        "–".to_owned()
    } else {
        format_window_right_text(win.utilization, &win.status).0
    }
}

/// About how wide the chip is with these windows. A vendor may name its windows at length.
fn chip_width(windows: &[&QuotaWindow], now_ms: i64) -> f32 {
    let window = |w: &&QuotaWindow| (quota_row_label(w).chars().count() + share(w, now_ms).chars().count()) as f32 * CHAR_W + SHARE_GAP;
    CHIP_PAD_W + windows.iter().map(window).sum::<f32>() + windows.len().saturating_sub(1) as f32 * WINDOW_GAP
}

/// How long to wait before looking at a window that starts again at `at`.
fn wait_for(at: i64, now_ms: i64) -> Duration {
    Duration::from_millis((at - now_ms).clamp(1, WAIT_MAX_MS).unsigned_abs())
}

fn level(win: &QuotaWindow, now_ms: i64) -> Option<Level> {
    match window_tone(win) {
        _ if window_is_over(win, now_ms) => None,
        BarTone::Danger => Some(Level::Danger),
        BarTone::Warning => Some(Level::Warning),
        BarTone::Default => None,
    }
}

/// The name of a window where there is room for it.
fn long_label(win: &QuotaWindow) -> String {
    let short = quota_row_label(win);
    match short.as_str() {
        "5h" => "5-hour limit".to_owned(),
        "7d" => "Weekly limit".to_owned(),
        _ => short,
    }
}

/// "5-hour limit 42% used. Resets 12:25 (in 2h15m)".
fn sentence(win: &QuotaWindow, clock: &Clock) -> String {
    let used = match share(win, clock.now_ms).as_str() {
        "–" => "not known".to_owned(),
        "Limit" => "reached".to_owned(),
        percent if win.status == QUOTA_STATUS_ALLOWED_WARNING => format!("{percent} used, close to the limit"),
        percent => format!("{percent} used"),
    };
    let name = if win.group.is_empty() { long_label(win) } else { format!("{}, {}", win.group, long_label(win)) };
    format!("{name} {used}. {}", format_window_reset(&win.resets_at, clock))
}

impl Composer {
    /// The accounts store whose windows this composer shows.
    pub fn set_accounts(&mut self, accounts: Entity<AccountsStore>, cx: &mut Context<Self>) {
        let redraw = cx.observe(&accounts, |_, _, cx| cx.notify());
        self.listening.push(redraw);
        self.accounts = Some(accounts);
        cx.notify();
    }

    /// The account the session runs on, or a new one would, when its windows are known.
    pub(crate) fn limits_account<'a>(&self, cx: &'a App) -> Option<&'a Account> {
        let st = self.store.read(cx).state();
        let vendor = match st.target() {
            ComposerTarget::Session(_) => st.info()?.vendor?,
            ComposerTarget::Draft(_) => st.draft()?.choice.vendor?,
            ComposerTarget::None => return None,
        };
        let accounts = self.accounts.as_ref()?;
        accounts.read(cx).state().of(vendor).filter(|a| a.quota_known && !a.windows.is_empty())
    }

    /// Draws again when the first running window starts again, so that its old share does not stay on screen.
    fn await_reset(&mut self, now_ms: i64, cx: &mut Context<Self>) {
        let next = self.limits_account(cx).and_then(|a| next_reset_ms(&a.windows, now_ms));
        if self.limits_wait.as_ref().map(|(at, _)| *at) == next {
            return;
        }
        self.limits_wait = next.map(|at| {
            let after = wait_for(at, now_ms);
            let wait = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(after).await;
                let _ = this.update(cx, |this, cx| {
                    this.limits_wait = None;
                    cx.notify();
                });
            });
            (at, wait)
        });
    }

    /// The chip, with as many windows as the row has room for; its width is counted in `chips`. While its panel is open
    /// it stays, whatever the room.
    pub(crate) fn limits_now(&mut self, narrow: bool, avail: Option<f32>, chips: &mut Chips, cx: &mut Context<Self>) -> Option<Div> {
        let clock = Clock::system();
        self.await_reset(clock.now_ms, cx);
        let open = self.panel_open(Kind::Limits);
        let account = self.limits_account(cx);
        let named = account.map(|a| headline_windows(&a.windows)).unwrap_or_default();
        let one = account.and_then(|a| fullest(&a.windows, clock.now_ms).or(a.windows.first()));
        let one = one?;
        let (subagents, team) = self.pill_agents(cx);
        // One window is all a narrow row shows, and all there is to say of an account whose windows have no short names.
        let short = named.is_empty() || narrow;
        let alone = chip_width(&[one], clock.now_ms);
        let room = match avail {
            Some(avail) => {
                limits_room(avail, *chips, (if short { alone } else { chip_width(&named, clock.now_ms) }, alone), subagents, team)
            }
            None => LimitsRoom::Named,
        };
        let shown = match room {
            LimitsRoom::Named if !short => named.clone(),
            LimitsRoom::Named | LimitsRoom::Fullest => vec![one],
            LimitsRoom::None if open => vec![one],
            LimitsRoom::None => return None,
        };
        chips.limits = Some(chip_width(&shown, clock.now_ms));
        let said = if named.is_empty() { &shown } else { &named };
        let spoken = SharedString::from(said.iter().map(|w| sentence(w, &clock)).collect::<Vec<_>>().join("\n"));
        let windows: Vec<(String, String, Option<Level>)> =
            shown.iter().map(|w| (quota_row_label(w), share(w, clock.now_ms), level(w, clock.now_ms))).collect();
        Some(self.limits_chip(windows, spoken, open, cx))
    }

    fn limits_chip(&self, windows: Vec<(String, String, Option<Level>)>, spoken: SharedString, open: bool, cx: &mut Context<Self>) -> Div {
        let t = Tokens::of(cx).clone();
        let item = |(name, share, level): (String, String, Option<Level>)| {
            let tone = |rest: Hsla| level.map_or(rest, |level| t.level(level));
            h_flex()
                .gap(px(SHARE_GAP))
                .flex_shrink_0()
                .child(div().text_color(tone(t.fg_subtle)).child(name))
                .child(div().text_color(tone(t.fg_muted)).child(share))
        };
        let face =
            face().gap(px(WINDOW_GAP)).text_size(px(TEXT_SM)).font_features(tabular_figures()).children(windows.into_iter().map(item));
        let button = quiet_chip("composer-limits", spoken.clone(), open, cx)
            .child(face)
            .when(!open, |el| el.tooltip(spoken))
            .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(Kind::Limits, window, cx)));
        self.anchored_chip(Kind::Limits, button, cx).flex_shrink_0()
    }

    /// The panel's natural height, and its content: every window of the account.
    pub(crate) fn limits_panel(&mut self, cx: &mut Context<Self>) -> (f32, Div) {
        let t = Tokens::of(cx).clone();
        let clock = Clock::system();
        let body = v_flex().size_full().px(px(PANEL_PAD + PANEL_INSET)).py(px(PANEL_PAD + EDGE_Y));
        let Some(account) = self.limits_account(cx) else { return (2.0 * (PANEL_PAD + EDGE_Y) + HEAD_H, body) };
        let small = |text: String| div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(text);
        let age = format_age(&account.updated_at, clock.now_ms);
        let head = h_flex()
            .w_full()
            .h(px(HEAD_H))
            .flex_shrink_0()
            .items_start()
            .child(div().flex_1().text_size(px(TEXT_BODY)).font_weight(FontWeight::MEDIUM).text_color(t.fg).child("Limits"))
            .when(!age.is_empty(), |el| el.child(small(format!("Updated {age}"))));
        let (mut list_h, mut rows, mut group) = (0.0, Vec::new(), "");
        for (ix, win) in account.windows.iter().enumerate() {
            if win.group != group {
                group = &win.group;
                list_h += GROUP_H;
                rows.push(h_flex().h(px(GROUP_H)).flex_shrink_0().child(small(group.to_owned())).into_any_element());
            }
            list_h += ROW_H;
            let level = level(win, clock.now_ms);
            let (used, bar) = (share(win, clock.now_ms), if window_is_over(win, clock.now_ms) { 0.0 } else { win.utilization });
            let words = h_flex()
                .w_full()
                .text_size(px(TEXT_BODY))
                .font_features(tabular_figures())
                .child(div().flex_1().min_w_0().truncate().text_color(t.fg).child(long_label(win)))
                .child(div().flex_shrink_0().text_color(level.map_or(t.fg, |level| t.level(level))).child(used));
            let color = level.map_or(t.status_info, |level| t.level(level));
            let bar = gauge(("composer-limit", ix), bar, account.quota_gate, color, sentence(win, &clock), cx);
            rows.push(
                v_flex()
                    .w_full()
                    .h(px(ROW_H))
                    .flex_shrink_0()
                    .gap(px(3.0))
                    .child(words)
                    .child(bar)
                    .child(small(format_window_reset(&win.resets_at, &clock)))
                    .into_any_element(),
            );
        }
        list_h += rows.len().saturating_sub(1) as f32 * ROW_GAP;
        let list = v_flex()
            .id("composer-limits-list")
            .flex_1()
            .min_h_0()
            .gap(px(ROW_GAP))
            .overflow_y_scroll()
            .track_scroll(&self.panels.pop(Kind::Limits).scroll)
            .children(rows);
        (2.0 * (PANEL_PAD + EDGE_Y) + HEAD_H + list_h.min(LIST_MAX_H), body.child(head).child(list))
    }
}

#[cfg(test)]
mod tests {
    use fugue_store::parse_rfc3339_ms;

    use super::*;

    fn win(utilization: f64, status: &str) -> QuotaWindow {
        QuotaWindow {
            name: "five_hour".into(),
            utilization,
            resets_at: "2026-12-02T12:25:00Z".into(),
            status: status.into(),
            ..QuotaWindow::default()
        }
    }

    #[test]
    fn a_window_says_its_share_and_when_it_resets() {
        let clock = Clock::at(parse_rfc3339_ms("2026-12-02T10:10:00Z").unwrap_or_default());
        assert_eq!(sentence(&win(0.42, "allowed"), &clock), "5-hour limit 42% used. Resets 12:25 (in 2h15m)");
        assert_eq!(sentence(&win(1.0, "rejected"), &clock), "5-hour limit reached. Resets 12:25 (in 2h15m)");
    }

    #[test]
    fn a_warning_is_said_in_words_too() {
        let clock = Clock::at(parse_rfc3339_ms("2026-12-02T10:10:00Z").unwrap_or_default());
        assert_eq!(sentence(&win(0.4, "allowed_warning"), &clock), "5-hour limit 40% used, close to the limit. Resets 12:25 (in 2h15m)");
    }

    #[test]
    fn a_long_window_name_is_counted_as_wide_as_it_is() {
        let named = |name: &str| QuotaWindow { name: name.into(), utilization: 0.42, ..QuotaWindow::default() };
        let (short, long) = ([named("five_hour"), named("seven_day")], [named("primary"), named("secondary")]);
        let width = |two: &[QuotaWindow; 2]| chip_width(&[&two[0], &two[1]], 0);
        assert!(width(&long) >= width(&short) + 12.0 * 7.0, "{} {}", width(&short), width(&long));
    }

    #[test]
    fn the_wait_ends_at_the_reset_or_after_an_hour() {
        assert_eq!(wait_for(61_000, 1_000), Duration::from_secs(60));
        assert_eq!(wait_for(i64::MAX, 1), Duration::from_secs(3600));
    }

    #[test]
    fn a_window_that_is_over_neither_warns_nor_keeps_its_share() {
        let later = parse_rfc3339_ms("2026-12-02T13:00:00Z").unwrap_or_default();
        assert_eq!((share(&win(0.95, ""), later), level(&win(0.95, ""), later)), ("–".to_owned(), None));
        assert_eq!(sentence(&win(0.95, ""), &Clock::at(later)), "5-hour limit not known. Reset passed (12:25)");
        let before = later - 3_600_000;
        assert_eq!((share(&win(0.95, ""), before), level(&win(0.95, ""), before)), ("95%".to_owned(), Some(Level::Danger)));
    }
}
