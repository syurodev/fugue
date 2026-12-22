//! Structured diff renderer for `TranscriptItemDetail` (FUG-553).
//!
//! Shares the visual language of `row_diff.rs` with `tabular_figures()` line numbers, horizontal scroll,
//! bounded vertical height, and a Copy button that copies diff lines without line numbers.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, FontWeight, Hsla, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use fugue_store::{DetailLabels, DiffBody, DiffFile, DiffLineKind};
use ui_kit::{
    h_scroll, scroll_y, tabular_figures, Tokens, H_SCROLL_BAR_H, LINE_CAPTION, RADIUS_MD, SCROLL_MAX_TEXT, TEXT_CAPTION, TEXT_SM,
};

use crate::trow::Ctx;
use crate::trow_detail_blocks::block_header;
use ui_kit::px;

pub fn render(item_id: &str, diff: &DiffBody, labels: &DetailLabels, ctx: &Ctx, cx: &App) -> AnyElement {
    let mut out = v_flex().w_full().min_w_0().gap_2();
    for (idx, file) in diff.files.iter().enumerate() {
        let key = format!("{item_id}:diff:{idx}");
        out = out.child(render_file(&key, file, labels, ctx, cx));
    }
    out.into_any_element()
}

fn render_file(key: &str, file: &DiffFile, labels: &DetailLabels, ctx: &Ctx, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    let title = if !file.old_path.is_empty() && file.old_path != file.path {
        format!("{} \u{2192} {}", file.old_path, file.path)
    } else {
        file.path.clone()
    };
    let copy_text = diff_text_without_line_numbers(file);
    let copy_opt = (!copy_text.is_empty()).then_some(copy_text.as_str());
    let header_bar = block_header(key, &title, copy_opt, labels, false, ctx, cx);
    let stats = h_flex()
        .px_3()
        .pb_1()
        .gap_2()
        .border_b_1()
        .border_color(t.border_subtle)
        .font_features(tabular_figures())
        .text_size(px(TEXT_CAPTION))
        .when(file.added > 0, |el| el.child(div().text_color(t.status_success).child(format!("+{}", file.added))))
        .when(file.removed > 0, |el| el.child(div().text_color(t.status_danger).child(format!("\u{2212}{}", file.removed))));

    let tint = |kind: DiffLineKind| -> (Option<Hsla>, Hsla, &'static str) {
        match kind {
            DiffLineKind::Add => (Some(t.diff_add_bg), t.fg, "+"),
            DiffLineKind::Del => (Some(t.tone_danger.bg), t.fg, "\u{2212}"),
            DiffLineKind::Context | DiffLineKind::Unspecified => (None, t.fg_muted, " "),
        }
    };

    let mut lines = v_flex()
        .min_w_full()
        .flex_none()
        .pt_1()
        .pb(px(H_SCROLL_BAR_H))
        .font_family(mono)
        .text_size(px(TEXT_SM))
        .line_height(px(LINE_CAPTION));
    for hunk in &file.hunks {
        if !hunk.header.is_empty() {
            lines = lines.child(
                div()
                    .min_w_full()
                    .px_3()
                    .bg(t.fill_soft)
                    .text_color(t.fg_subtle)
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .child(SharedString::from(hunk.header.clone())),
            );
        }
        for line in &hunk.lines {
            let (bg, fg, sign) = tint(line.kind);
            let old_no = if line.old_line > 0 { line.old_line.to_string() } else { String::new() };
            let new_no = if line.new_line > 0 { line.new_line.to_string() } else { String::new() };
            lines = lines.child(
                h_flex()
                    .min_w_full()
                    .px_2()
                    .gap_2()
                    .text_color(fg)
                    .when_some(bg, |el, bg| el.bg(bg))
                    .child(
                        div()
                            .w(px(32.0))
                            .flex_shrink_0()
                            .text_right()
                            .text_color(t.fg_subtle)
                            .font_features(tabular_figures())
                            .child(SharedString::from(old_no)),
                    )
                    .child(
                        div()
                            .w(px(32.0))
                            .flex_shrink_0()
                            .text_right()
                            .text_color(t.fg_subtle)
                            .font_features(tabular_figures())
                            .child(SharedString::from(new_no)),
                    )
                    .child(div().w(px(12.0)).flex_shrink_0().child(sign))
                    .child(div().flex_none().whitespace_nowrap().child(SharedString::from(line.text.clone()))),
            );
        }
    }

    let scrolled = h_scroll(
        SharedString::from(format!("diff-x:{key}")),
        scroll_y(SharedString::from(format!("diff-y:{key}")), px(SCROLL_MAX_TEXT)).child(lines),
    );
    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(t.border_subtle)
        .bg(t.surface_base)
        .child(header_bar)
        .when(file.added > 0 || file.removed > 0, |el| el.child(stats))
        .child(scrolled)
        .into_any_element()
}

fn diff_text_without_line_numbers(file: &DiffFile) -> String {
    let mut out = String::new();
    for hunk in &file.hunks {
        if !hunk.header.is_empty() {
            out.push_str(&hunk.header);
            out.push('\n');
        }
        for line in &hunk.lines {
            let prefix = match line.kind {
                DiffLineKind::Add => '+',
                DiffLineKind::Del => '-',
                DiffLineKind::Context | DiffLineKind::Unspecified => ' ',
            };
            out.push(prefix);
            out.push_str(&line.text);
            out.push('\n');
        }
    }
    out
}
