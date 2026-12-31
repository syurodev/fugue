//! Structured diff renderer for `TranscriptItemDetail` (FUG-553).
//!
//! Shares the visual language of `row_diff.rs` with `tabular_figures()` line numbers, horizontal scroll,
//! bounded vertical height, and a Copy button that copies diff lines without line numbers.

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Hsla, SharedString};
use gpui_component::{h_flex, v_flex, ActiveTheme as _};

use fugue_store::{DetailLabels, DiffBody, DiffFile, DiffLineKind};
use ui_kit::{h_scroll, scroll_y, tabular_figures, Tokens, LINE_CAPTION, SCROLL_MAX_TEXT, TEXT_CAPTION, TEXT_SM};

use crate::diff_text::{self, DiffRow};
use crate::trow::Ctx;
use crate::trow_colours::{self, Spans};
use crate::trow_detail_blocks::{block_header, tool_card};
use ui_kit::px;

pub fn render(item_id: &str, diff: &DiffBody, labels: &DetailLabels, ctx: &Ctx, cx: &App) -> AnyElement {
    let mut out = v_flex().w_full().min_w_0().gap_2();
    let colours = trow_colours::diff(item_id, &diff.files, cx);
    let mut colours = colours.iter();
    for (idx, file) in diff.files.iter().enumerate() {
        let key = format!("{item_id}:diff:{idx}");
        out = out.child(render_file(&key, file, &mut colours, labels, ctx, cx));
    }
    out.into_any_element()
}

fn render_file<'a>(
    key: &str,
    file: &DiffFile,
    colours: &mut impl Iterator<Item = &'a Spans>,
    labels: &DetailLabels,
    ctx: &Ctx,
    cx: &App,
) -> AnyElement {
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

    let tint = |kind: DiffLineKind| -> (Option<Hsla>, Hsla, char) {
        match kind {
            DiffLineKind::Add => (Some(t.diff_add_bg), t.fg, '+'),
            DiffLineKind::Del => (Some(t.tone_danger.bg), t.fg, '\u{2212}'),
            DiffLineKind::Context | DiffLineKind::Unspecified => (None, t.fg_muted, ' '),
        }
    };

    let digits = |n: u32| n.checked_ilog10().map_or(1, |d| d as usize + 1);
    let width = file.hunks.iter().flat_map(|h| &h.lines).map(|l| digits(l.old_line.max(l.new_line))).max().unwrap_or(1).max(3);
    let number = |n: u32| if n > 0 { format!("{n:>width$}") } else { " ".repeat(width) };
    let mut rows = Vec::new();
    for hunk in &file.hunks {
        if !hunk.header.is_empty() {
            let gutter = " ".repeat(2 * width + 3);
            rows.push(DiffRow { gutter, text: &hunk.header, color: t.fg_subtle, bold: true, tint: Some(t.fill_soft), spans: Vec::new() });
        }
        for line in &hunk.lines {
            let (tint, color, sign) = tint(line.kind);
            let gutter = format!("{} {} {sign}", number(line.old_line), number(line.new_line));
            let spans = colours.next().cloned().unwrap_or_default();
            rows.push(DiffRow { gutter, text: &line.text, color, bold: false, tint, spans });
        }
    }
    let lines =
        div().min_w_full().flex_none().font_family(mono).text_size(px(TEXT_SM)).line_height(px(LINE_CAPTION)).child(diff_text::lines(
            format!("diff-text:{key}"),
            &rows,
            t.fg_subtle,
        ));

    let scrolled = h_scroll(
        SharedString::from(format!("diff-x:{key}")),
        scroll_y(SharedString::from(format!("diff-y:{key}")), px(SCROLL_MAX_TEXT)).child(lines),
    );
    tool_card(t).child(header_bar).when(file.added > 0 || file.removed > 0, |el| el.child(stats)).child(scrolled).into_any_element()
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
