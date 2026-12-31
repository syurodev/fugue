//! The marks of the code view (FUG-496). The tint of the added and changed rows is the editor's own
//! decoration. The green and amber bars with their round ends, and the small red line of a deleted
//! place on the boundary of two rows, are drawn over the gutter: the editor's bars are square and
//! join where colours meet.
//!
//! Owner: the Kit layer. Callers: `code_layer` and the Code module.

use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, App, Div, ElementId, Hsla, SharedString, Stateful, Window};
use gpui_component::input::{LineDecoration, LineDecorationProvider};

use crate::px;
use crate::rows::keep_activation;
use crate::theme::Tokens;

/// The height of the red line of a deleted place, and in the code view of the area that takes its press.
const LINE_H: f32 = 2.0;
pub(crate) const DELETED_HIT_H: f32 = 12.0;

/// What of a red line can be pressed, and where the line lies in it, in screen pixels. The area is
/// larger than the line so that the first press finds it.
#[derive(Clone, Copy, Debug)]
pub struct MarkArea {
    pub width: f32,
    pub height: f32,
    pub line_left: f32,
    pub line_top: f32,
    pub line_width: f32,
}

/// Where the pressed area of a mark at `boundary` stands in a view `height` high, and where the line
/// is inside it. At the top and at the bottom of the view the area stays inside and the line on the
/// edge. All in screen pixels, `hit` and `line` being the two heights.
pub(crate) fn deleted_place(boundary: f32, height: f32, hit: f32, line: f32) -> (f32, f32) {
    let top = (boundary - hit / 2.0).min(height - hit).max(0.0);
    (top, (boundary - line / 2.0 - top).clamp(0.0, hit - line))
}

/// The red line of a deleted place and the area that takes its press, as `area` says. A press, Enter
/// or Space runs `on_press`. While the pointer is in the area the line is stronger and nothing moves.
pub fn deleted_line(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    area: MarkArea,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let t = Tokens::of(cx);
    let (rest, strong, ring) = (t.status_danger.opacity(0.75), t.status_danger, t.row_cursor());
    let id: ElementId = id.into();
    let group = SharedString::from(format!("deleted:{id}"));
    let line = div()
        .absolute()
        .left(gpui::px(area.line_left))
        .top(gpui::px(area.line_top))
        .w(gpui::px(area.line_width))
        .h(px(LINE_H))
        .rounded_full()
        .bg(rest)
        .group_hover(group.clone(), |line| line.bg(strong));
    div()
        .id(id)
        .debug_selector(|| "deleted-line".into())
        .group(group)
        .relative()
        .w(gpui::px(area.width))
        .h(gpui::px(area.height))
        .cursor_pointer()
        // The press is the line's alone; the wheel still scrolls the code.
        .block_mouse_except_scroll()
        .tab_index(0)
        .role(gpui::accesskit::Role::Button)
        .aria_label(label.into())
        .focus_visible(move |held| held.border_1().border_color(ring).rounded(gpui::px(area.height / 2.0)))
        .on_click(move |_, window, cx| on_press(window, cx))
        .on_key_down(keep_activation)
        .child(line)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTone {
    Added,
    Changed,
}

/// A run of marked rows of the text, from 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBar {
    pub rows: Range<usize>,
    pub tone: BarTone,
}

fn colors(tone: BarTone, cx: &App) -> (Hsla, Hsla) {
    let t = Tokens::of(cx);
    match tone {
        BarTone::Added => (t.status_success, t.tone_success.bg),
        BarTone::Changed => (t.status_warning, t.tone_warning.bg),
    }
}

/// The tint behind the marked rows.
pub(crate) struct CodeTints(pub Rc<[CodeBar]>);

impl LineDecorationProvider for CodeTints {
    fn line_decorations(&self, rows: Range<usize>, cx: &App) -> Vec<LineDecoration> {
        // The bars are in the order of the text: the first that can be seen is looked up.
        let from = self.0.partition_point(|bar| bar.rows.end <= rows.start);
        let seen = self.0.iter().skip(from).take_while(|bar| bar.rows.start < rows.end);
        seen.flat_map(|bar| {
            let tint = colors(bar.tone, cx).1;
            let shown = bar.rows.start.max(rows.start)..bar.rows.end.min(rows.end);
            shown.map(move |row| LineDecoration::new(row).with_background(tint))
        })
        .collect()
    }
}

/// The width of a side bar, and how much shorter than its rows it is at each end, so that two
/// colours one below the other do not touch.
const BAR_W: f32 = 3.0;
const BAR_SHORT: f32 = 1.0;

/// One bar as drawn: where it starts in the view and how high it is, in screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BarSegment {
    pub top: f32,
    pub height: f32,
    pub tone: BarTone,
}

/// The bars of `bars` (in the order of the text): rows of one tone that follow each other are one
/// bar, cut in two where removed lines are opened before a row of `split_before` (in order).
/// `top` says where a row starts in the view, `short` is taken off each end. A bar that leaves the
/// view keeps its whole length, so what the view cuts has no round end there.
pub(crate) fn bar_segments(
    bars: &[CodeBar],
    split_before: &[usize],
    row_height: f32,
    short: f32,
    top: impl Fn(usize) -> f32,
) -> Vec<BarSegment> {
    let mut runs: Vec<(Range<usize>, BarTone)> = Vec::new();
    for bar in bars.iter().filter(|bar| !bar.rows.is_empty()) {
        match runs.last_mut().filter(|(rows, tone)| rows.end == bar.rows.start && *tone == bar.tone) {
            Some((rows, _)) => rows.end = bar.rows.end,
            None => runs.push((bar.rows.clone(), bar.tone)),
        }
    }
    let mut segments = Vec::with_capacity(runs.len());
    for (rows, tone) in runs {
        let mut from = rows.start;
        let cuts = split_before.iter().copied().filter(|cut| *cut > rows.start && *cut < rows.end);
        for to in cuts.chain([rows.end]) {
            let start = top(from) + short;
            let height = top(to - 1) + row_height - short - start;
            segments.push(BarSegment { top: start, height: height.max(0.0), tone });
            from = to;
        }
    }
    segments
}

/// The bars, each with where its top stands in the view. The layer places them: an element that is
/// the root of its own layout cannot place itself.
pub(crate) fn code_bar_layer(
    bars: &[CodeBar],
    split_before: &[usize],
    row_height: f32,
    top: impl Fn(usize) -> f32,
    cx: &App,
) -> Vec<(Div, f32)> {
    let segments = bar_segments(bars, split_before, row_height, f32::from(px(BAR_SHORT)), top);
    let drawn = segments.into_iter().map(|bar| {
        // Fully round: the radius is half the width.
        let drawn = div().w(px(BAR_W)).h(gpui::px(bar.height)).rounded_full().bg(colors(bar.tone, cx).0);
        (drawn.debug_selector(|| "code-bar".into()), bar.top)
    });
    drawn.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(rows: Range<usize>, tone: BarTone) -> CodeBar {
        CodeBar { rows, tone }
    }

    fn drawn(bars: &[CodeBar], split: &[usize], opened: usize) -> Vec<(f32, f32)> {
        // Rows of 20; three opened rows stand before row `opened`.
        let top = move |row: usize| (row + if row >= opened { 3 } else { 0 }) as f32 * 20.0;
        bar_segments(bars, split, 20.0, 1.0, top).iter().map(|bar| (bar.top, bar.height)).collect()
    }

    #[test]
    fn a_run_of_one_colour_is_one_bar_short_at_both_ends() {
        use BarTone::{Added, Changed};
        let bars = [bar(1..3, Added), bar(3..4, Added), bar(4..5, Changed), bar(6..7, Changed)];
        assert_eq!(drawn(&bars, &[], 100), [(21.0, 58.0), (81.0, 18.0), (121.0, 18.0)]);
    }

    #[test]
    fn a_run_splits_where_removed_lines_open_inside_it() {
        let bars = [bar(1..4, BarTone::Added)];
        assert_eq!(drawn(&bars, &[2], 2), [(21.0, 18.0), (101.0, 38.0)]);
        // Opened before the run's first row, or after its last: it stays one.
        assert_eq!(drawn(&bars, &[1], 1), [(81.0, 58.0)]);
        assert_eq!(drawn(&bars, &[4], 4), [(21.0, 58.0)]);
    }

    #[test]
    fn a_mark_lies_on_the_boundary_and_on_the_edge_at_the_ends() {
        assert_eq!(deleted_place(40.0, 200.0, 8.0, 2.0), (36.0, 3.0));
        assert_eq!(deleted_place(0.0, 200.0, 8.0, 2.0), (0.0, 0.0));
        assert_eq!(deleted_place(200.0, 200.0, 8.0, 2.0), (192.0, 6.0));
    }
}
