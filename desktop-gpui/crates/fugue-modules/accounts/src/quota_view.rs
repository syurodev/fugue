//! The quota rows of a card (DA-E14, DA-E23): one row per window, under a title per group when the vendor
//! groups its windows. A row is a short label, a gauge marked at the host's team gate, the percentage or
//! "Limit", and the reset time in its tooltip. With no windows it is a muted note, or nothing.

use fugue_store::{
    format_window_right_text, format_window_tooltip, group_windows, quota_row_label, window_tone, Account, BarTone, Clock, QuotaWindow,
};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, ElementId, FontWeight, SharedString, Window};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{gauge, lucide, Level, Tokens, ICON_SM};

use crate::chip::empty_quota_message;
use crate::vendor::vendor_display_name;
use crate::view::AccountsView;
use ui_kit::px;

fn bar_level(win: &QuotaWindow) -> Level {
    match window_tone(win) {
        BarTone::Danger => Level::Danger,
        BarTone::Warning => Level::Warning,
        BarTone::Default => Level::Success,
    }
}

fn row(account: &Account, win: &QuotaWindow, clock: &Clock, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let (fg, muted, danger) = (t.fg, t.fg_muted, t.status_danger);
    let label = quota_row_label(win);
    let (right, rejected) = format_window_right_text(win.utilization, &win.status);
    let tip: SharedString = format_window_tooltip(&win.resets_at, account.quota_gate, clock).into();
    let name = vendor_display_name(&account.vendor);
    let subject = if win.group.is_empty() { format!("{name} {label}") } else { format!("{name} {} {label}", win.group) };
    let color = t.level(bar_level(win));
    let id: ElementId = SharedString::from(format!("quota-{}-{}", account.vendor, win.name)).into();
    h_flex()
        .id(id.clone())
        .w_full()
        .gap_2()
        .items_center()
        .py(px(2.0))
        .tooltip(move |window: &mut Window, cx: &mut App| Tooltip::new(tip.clone()).build(window, cx))
        .child(div().min_w(px(28.0)).max_w(px(128.0)).flex_shrink_0().truncate().text_size(px(12.0)).text_color(muted).child(label))
        .child(div().flex_1().min_w_0().child(gauge(
            (id, "bar"),
            win.utilization,
            account.quota_gate,
            color,
            format!("{subject} quota"),
            cx,
        )))
        .child(
            div()
                .min_w(px(44.0))
                .flex_shrink_0()
                .text_right()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if rejected { danger } else { fg })
                .child(right),
        )
        .into_any_element()
}

impl AccountsView {
    pub(crate) fn quota_rows(account: &Account, clock: &Clock, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let (fg, muted) = (t.fg, t.fg_muted);
        if !account.quota_known || account.windows.is_empty() {
            let note = empty_quota_message(account);
            if note.is_empty() {
                return div().into_any_element();
            }
            return h_flex()
                .gap_2()
                .items_center()
                .text_size(px(12.0))
                .text_color(muted)
                .child(lucide(Lucide::CircleQuestionMark, ICON_SM, cx))
                .child(div().min_w_0().flex_1().child(note))
                .into_any_element();
        }
        let groups = group_windows(&account.windows);
        // A vendor that groups its windows gets a title per group; any other keeps the flat list.
        if groups.len() == 1 && groups[0].title.is_empty() {
            return v_flex()
                .w_full()
                .gap(px(6.0))
                .children(groups[0].windows.iter().map(|w| row(account, w, clock, cx)))
                .into_any_element();
        }
        v_flex()
            .w_full()
            .gap_2()
            .children(groups.iter().map(|group| {
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(div().text_size(px(13.0)).font_weight(FontWeight::MEDIUM).text_color(fg).child(group.title.to_owned()))
                    .children(group.windows.iter().map(|w| row(account, w, clock, cx)))
            }))
            .into_any_element()
    }
}
