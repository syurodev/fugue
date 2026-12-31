//! The lines of a diff (FUG-610), for the host's diffs and the demo's: a gutter of line numbers and signs, then the
//! code as one selectable text, so a drag keeps the line breaks and takes no number or sign with it. The tint of a
//! changed line is painted behind both, across the whole width.

use std::ops::Range;

use gpui::prelude::*;
use gpui::{canvas, div, fill, point, size, AnyElement, Bounds, FontWeight, HighlightStyle, Hsla, SharedString, StyledText};
use gpui_component::h_flex;
use ui_kit::{plain_text, px, H_SCROLL_BAR_H};

pub struct DiffRow<'a> {
    /// The line numbers and the sign, padded so that every row's is as wide.
    pub gutter: String,
    pub text: &'a str,
    pub color: Hsla,
    /// A hunk header stands out by weight.
    pub bold: bool,
    pub tint: Option<Hsla>,
    /// The syntax colours of parts of `text`, in order; the rest is in `color`.
    pub spans: Vec<(Range<usize>, HighlightStyle)>,
}

/// The text of one column, one line per row, and the colour of each line's range.
#[derive(Default)]
struct Column {
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
}

impl Column {
    fn push(&mut self, line: &str, color: Hsla, bold: bool, spans: &[(Range<usize>, HighlightStyle)]) {
        let start = self.text.len();
        // A line break inside a line would move every line below it off its number and tint.
        self.text.extend(line.chars().filter(|c| !matches!(c, '\n' | '\r')));
        if self.text.len() > start {
            let font_weight = bold.then_some(FontWeight::MEDIUM);
            let base = HighlightStyle { color: Some(color), font_weight, ..Default::default() };
            // A line that lost a break inside it has other places than its colours say.
            let end = self.text.len();
            let spans = if end - start == line.trim_end_matches(['\n', '\r']).len() { spans } else { &[] };
            let mut at = start;
            for (range, style) in spans {
                let (from, to) = (start + range.start, (start + range.end).min(end));
                if from < at || from >= to {
                    continue;
                }
                if from > at {
                    self.highlights.push((at..from, base));
                }
                self.highlights.push((from..to, HighlightStyle { color: style.color.or(base.color), ..*style }));
                at = to;
            }
            if at < end {
                self.highlights.push((at..end, base));
            }
        }
        self.text.push('\n');
    }

    fn finish(mut self) -> (SharedString, Vec<(Range<usize>, HighlightStyle)>) {
        self.text.pop();
        (self.text.into(), self.highlights)
    }
}

fn columns(rows: &[DiffRow], gutter_color: Hsla) -> (Column, Column) {
    let (mut gutter, mut code) = (Column::default(), Column::default());
    for row in rows {
        gutter.push(&row.gutter, gutter_color, false, &[]);
        code.push(row.text, row.color, row.bold, &row.spans);
    }
    (gutter, code)
}

/// The block of lines, never wrapped: it is as wide as its widest line and at least as wide as its place. Its font
/// and line height are those of the element it is placed in.
pub fn lines(id: impl Into<SharedString>, rows: &[DiffRow], gutter_color: Hsla) -> AnyElement {
    let (gutter, code) = columns(rows, gutter_color);
    let (gutter, numbers) = gutter.finish();
    let (code, colors) = code.finish();
    let tints: Vec<(usize, Hsla)> = rows.iter().enumerate().filter_map(|(ix, row)| Some((ix, row.tint?))).collect();
    let behind = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let line = window.line_height();
            for (ix, tint) in tints {
                let top = bounds.top() + line * ix as f32;
                window.paint_quad(fill(Bounds::new(point(bounds.left(), top), size(bounds.size.width, line)), tint));
            }
        },
    )
    .absolute()
    .size_full();
    let text = h_flex()
        .items_start()
        .px_3()
        .gap_2()
        .whitespace_nowrap()
        .child(div().flex_none().child(StyledText::new(gutter).with_highlights(numbers)))
        .child(div().flex_none().child(plain_text(id.into(), code).highlights(colors)));
    div()
        .min_w_full()
        .flex_none()
        .pt_1()
        .pb(px(H_SCROLL_BAR_H))
        .child(div().relative().min_w_full().child(behind).child(text))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn syntax_colours_lie_over_the_colour_of_the_row() {
        let (base, mut keyword) = (Hsla::default(), Hsla::default());
        keyword.a = 1.0;
        let style = HighlightStyle { color: Some(keyword), ..Default::default() };
        let row = DiffRow { gutter: "1".into(), text: "let a", color: base, bold: false, tint: None, spans: vec![(0..3, style)] };
        let (_, code) = columns(&[row], base);
        let painted: Vec<_> = code.finish().1.iter().map(|(range, style)| (range.clone(), style.color)).collect();
        assert_eq!(painted, [(0..3, Some(keyword)), (3..5, Some(base))]);
    }

    #[test]
    fn a_line_that_lost_a_break_inside_it_takes_no_syntax_colours() {
        let (base, mut keyword) = (Hsla::default(), Hsla::default());
        keyword.a = 1.0;
        let style = HighlightStyle { color: Some(keyword), ..Default::default() };
        let row = DiffRow { gutter: "1".into(), text: "a\rlet", color: base, bold: false, tint: None, spans: vec![(2..5, style)] };
        let (_, code) = columns(&[row], base);
        let painted: Vec<_> = code.finish().1.iter().map(|(range, style)| (range.clone(), style.color)).collect();
        assert_eq!(painted, [(0..4, Some(base))]);
    }

    #[test]
    fn every_row_is_one_line_of_each_column() {
        let color = Hsla::default();
        let row = |gutter: &str, text| DiffRow { gutter: gutter.into(), text, color, bold: false, tint: None, spans: Vec::new() };
        let (gutter, code) = columns(&[row("1 +", "a\r"), row("2  ", ""), row("3 -", "  b")], color);
        assert_eq!(gutter.finish().0.as_ref(), "1 +\n2  \n3 -");
        let (text, highlights) = code.finish();
        assert_eq!(text.as_ref(), "a\n\n  b");
        assert_eq!(highlights.iter().map(|(range, _)| range.clone()).collect::<Vec<_>>(), [0..1, 3..6]);
    }
}
