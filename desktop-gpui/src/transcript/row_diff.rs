//! A small unified diff: path and counts in a header, then one tinted line per change.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{div, px, App, Hsla, IntoElement};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use super::model::{Diff, DiffOp};
use crate::theme::{Tokens, RADIUS_MD};

pub fn render(diff: &Arc<Diff>, cx: &App) -> impl IntoElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let tint = |op: DiffOp| -> (Option<Hsla>, Hsla, &'static str) {
        match op {
            DiffOp::Add => (Some(t.status_success.opacity(0.14)), t.fg, "+"),
            DiffOp::Remove => (Some(t.tone_danger.bg), t.fg, "-"),
            DiffOp::Hunk => (Some(t.fill_soft), t.fg_subtle, " "),
            DiffOp::Context => (None, t.fg_muted, " "),
        }
    };
    let header = h_flex()
        .h(px(28.0))
        .px_3()
        .gap_2()
        .items_center()
        .border_b_1()
        .border_color(t.border_subtle)
        .child(div().text_size(px(12.0)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg).child(diff.path.clone()))
        .child(div().text_size(px(11.0)).text_color(t.status_success).child(format!("+{}", diff.added)))
        .child(div().text_size(px(11.0)).text_color(t.tone_danger.fg).child(format!("-{}", diff.removed)));
    let lines = v_flex().py_1().font_family(mono).text_size(px(12.0)).line_height(px(16.0)).children(diff.lines.iter().map(|line| {
        let (bg, fg, sign) = tint(line.op);
        h_flex()
            .w_full()
            .px_3()
            .text_color(fg)
            .when_some(bg, |el, bg| el.bg(bg))
            .child(div().w(px(14.0)).flex_shrink_0().child(sign))
            .child(div().min_w_0().whitespace_nowrap().child(line.text.clone()))
    }));
    v_flex().w_full().overflow_hidden().rounded(px(RADIUS_MD)).border_1().border_color(t.border_subtle).child(header).child(lines)
}
