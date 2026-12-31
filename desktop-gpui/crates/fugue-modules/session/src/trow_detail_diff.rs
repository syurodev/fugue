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

    let rows = diff_rows(file, colours, t);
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

/// The rows of a file's card: a hunk's header, then its lines, each with the next of `colours`, which has one place
/// for every line of the diff and none for a header.
fn diff_rows<'a, 'c>(file: &'a DiffFile, colours: &mut impl Iterator<Item = &'c Spans>, t: &Tokens) -> Vec<DiffRow<'a>> {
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
    rows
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

#[cfg(test)]
mod tests {
    use fugue_store::{DetailDiffLine as DiffLine, DiffHunk};
    use gpui::HighlightStyle;

    use super::*;

    #[gpui::test]
    fn every_line_gets_its_own_colours_and_a_header_takes_none(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            ui_kit::apply(gpui_component::ThemeMode::Dark, cx);
            let line = |text: &str| DiffLine { kind: DiffLineKind::Add, text: text.into(), old_line: 0, new_line: 1 };
            let hunk = |text| DiffHunk { header: "@@".into(), old_start: 1, new_start: 1, lines: vec![line(text)] };
            let file = DiffFile { path: "a.rs".into(), old_path: String::new(), added: 2, removed: 0, hunks: vec![hunk("a"), hunk("bb")] };
            let colours: Vec<Spans> = vec![vec![(0..1, HighlightStyle::default())], vec![(0..2, HighlightStyle::default())]];
            let rows = diff_rows(&file, &mut colours.iter(), Tokens::of(cx));
            let got: Vec<_> = rows.iter().map(|row| (row.text, row.spans.first().map(|(range, _)| range.end))).collect();
            assert_eq!(got, [("@@", None), ("a", Some(1)), ("@@", None), ("bb", Some(2))]);
        });
    }
}
