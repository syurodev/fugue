//! A small unified diff: path and counts in a header, then one tinted line per change.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, App, Hsla, IntoElement};
use gpui_component::tooltip::Tooltip;
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use fugue_store::{Diff, DiffOp};
use ui_kit::px;
use ui_kit::{h_scroll, Tokens, H_SCROLL_BAR_H, RADIUS_MD};

pub fn render(id: u64, diff: &Arc<Diff>, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let tint = |op: DiffOp| -> (Option<Hsla>, Hsla, &'static str) {
        match op {
            DiffOp::Add => (Some(t.diff_add_bg), t.fg, "+"),
            DiffOp::Remove => (Some(t.tone_danger.bg), t.fg, "-"),
            DiffOp::Hunk => (Some(t.fill_soft), t.fg_subtle, " "),
            DiffOp::Context => (None, t.fg_muted, " "),
        }
    };
    // A narrow slot cannot hold a long path: it ends in an ellipsis (the tooltip shows all of it) and the counts stay.
    let full = diff.path.clone();
    let path = div()
        .id(("diff-path", id))
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(t.fg)
        .tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
        .child(diff.path.clone());
    let header = h_flex()
        .h(px(28.0))
        .px_3()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(t.border_subtle)
        .child(path)
        .child(div().flex_shrink_0().text_size(px(11.0)).text_color(t.status_success).child(format!("+{}", diff.added)))
        .child(div().flex_shrink_0().text_size(px(11.0)).text_color(t.tone_danger.fg).child(format!("-{}", diff.removed)));
    // Lines are never wrapped: the block grows to its widest line and scrolls sideways under the header, so a
    // tint spans the whole line however long it is. The strip under the last line is kept for the scrollbar.
    let lines = v_flex()
        .min_w_full()
        .flex_none()
        .pt_1()
        .pb(px(H_SCROLL_BAR_H))
        .font_family(mono)
        .text_size(px(12.0))
        .line_height(px(16.0))
        .children(diff.lines.iter().map(|line| {
            let (bg, fg, sign) = tint(line.op);
            h_flex()
                .min_w_full()
                .px_3()
                .text_color(fg)
                .when_some(bg, |el, bg| el.bg(bg))
                .child(div().w(px(14.0)).flex_shrink_0().child(sign))
                .child(div().flex_none().whitespace_nowrap().child(line.text.clone()))
        }));
    v_flex()
        .w_full()
        .overflow_hidden()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .child(header)
        .child(h_scroll(("diff-scroll", id), lines))
}
