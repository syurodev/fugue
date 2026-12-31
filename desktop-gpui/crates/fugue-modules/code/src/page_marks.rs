//! The changed-line marks of the reading view (FUG-496): a side bar by each piece with a changed
//! line, and the removed lines between pieces, where the red line is.
//!
//! Owner: the code module (FUG-496). Callers: the slot and its reading view.

use std::collections::HashMap;
use std::rc::Rc;

use fugue_docview::Piece;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString, Window};
use gpui_component::ActiveTheme as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{copy_text, deleted_line, h_scroll, px, row_icon_button, screen_px, BarTone, CodeBar, MarkArea, Place, Tokens, RADIUS_SM};

use crate::old_block::old_row;
use crate::unfold::Shown;

const BAR_W: f32 = 3.0;
/// The strip under the removed lines that the scrollbar lies over.
const BAR_ROOM: f32 = 8.0;
/// The bar and the red line stand in the page's left margin.
const MARGIN_LEFT: f32 = 8.0;
/// The room a document keeps at the slot's left edge inside its pieces; the slot keeps the same round a file.
pub(crate) const EDGE: f32 = 4.0;
const LINE_W: f32 = 10.0;
/// What takes the press of a red line: from the slot's left edge, lying in the room a piece has above
/// its text, so that no press meant for text is taken.
const PRESS_W: f32 = 28.0;
const PRESS_H: f32 = 14.0;
/// How far it reaches above a boundary between pieces: the upper half of the line.
const PRESS_ABOVE: f32 = 1.0;
/// The room under the last piece for a red line at the end of the document, which nothing follows.
const END_ROOM: f32 = 13.0;
/// A row of removed text, in times the mono font's size.
const ROW: f32 = 1.5;

type Blocks = HashMap<u32, (Shown, SharedString)>;

/// What a press on a red line does to one change: shows its old lines, or hides them.
pub(crate) type Press = Rc<dyn Fn(u32, &mut App)>;

/// The one place at a boundary of the page: all the old lines there, in the order of the file.
#[derive(Clone, Default)]
pub(crate) struct PagePlace {
    /// The changes whose lines stand here.
    pub ids: Vec<u32>,
    pub open: Vec<u32>,
    pub blocks: Vec<(Shown, SharedString)>,
}

impl PagePlace {
    /// The changes a press is to turn: what is open closes, else all open.
    pub(crate) fn turns(&self) -> Vec<u32> {
        if self.open.is_empty() {
            self.ids.clone()
        } else {
            self.open.clone()
        }
    }
}

#[derive(Default)]
pub(crate) struct PageMarks {
    tones: HashMap<usize, BarTone>,
    /// The last piece of the document.
    last: usize,
    /// Lines removed at the very top of the document.
    top: PagePlace,
    /// By the piece each stands under.
    under: HashMap<usize, PagePlace>,
}

/// The piece the old lines shown above line `row` stand under: the one that holds the line before.
/// `None` when nothing is before it. `spans` are the first line and the number of lines of each piece.
pub(crate) fn under(spans: &[(u32, u32)], row: u32) -> Option<usize> {
    spans.partition_point(|span| span.0 < row).checked_sub(1)
}

/// The places of the page by boundary: the top, and under each piece.
fn boundaries(spans: &[(u32, u32)], places: &[Place], mut blocks: Blocks) -> (PagePlace, HashMap<usize, PagePlace>) {
    let (mut top, mut by_piece) = (PagePlace::default(), HashMap::<usize, PagePlace>::new());
    for place in places {
        let held = match under(spans, u32::try_from(place.row).unwrap_or(u32::MAX)) {
            Some(at) => by_piece.entry(at).or_default(),
            None => &mut top,
        };
        held.ids.push(place.id);
        held.open.extend(place.open.then_some(place.id));
        held.blocks.extend(blocks.remove(&place.id).filter(|(shown, _)| shown.rows > 0));
    }
    (top, by_piece)
}

/// The colour of a piece: changed if any line of it is, else added.
pub(crate) fn tone(bars: &[CodeBar], line: u32, lines: u32) -> Option<BarTone> {
    let (from, to) = (line as usize, (line + lines.max(1)) as usize);
    // The bars are in the order of the file.
    let first = bars.partition_point(|bar| bar.rows.end <= from);
    let mut held = bars[first..].iter().take_while(|bar| bar.rows.start < to).map(|bar| bar.tone);
    let first = held.next()?;
    Some(if first == BarTone::Changed || held.any(|tone| tone == BarTone::Changed) { BarTone::Changed } else { BarTone::Added })
}

impl PageMarks {
    pub(crate) fn new(pieces: &[Piece], bars: &[CodeBar], places: &[Place], blocks: Blocks) -> Self {
        let tones = pieces.iter().enumerate().filter_map(|(at, piece)| Some((at, tone(bars, piece.line, piece.lines)?))).collect();
        let spans: Vec<(u32, u32)> = pieces.iter().map(|piece| (piece.line, piece.lines)).collect();
        let (top, under) = boundaries(&spans, places, blocks);
        Self { tones, last: pieces.len().saturating_sub(1), top, under }
    }

    /// Puts the marks of piece `at` round `body`. `press` hears a red line.
    pub(crate) fn around(&self, at: usize, body: AnyElement, press: Press, cx: &App) -> AnyElement {
        let t = Tokens::of(cx);
        let tone = self.tones.get(&at).map(|tone| match tone {
            BarTone::Added => t.status_success,
            BarTone::Changed => t.status_warning,
        });
        let bar = tone.map(|color| {
            let bar = div().absolute().left(px(MARGIN_LEFT)).top(px(2.0)).bottom(px(2.0)).w(px(BAR_W)).rounded_full().bg(color);
            bar.debug_selector(|| "piece-bar".into())
        });
        let body = div().relative().w_full().child(body).children(bar);
        let above = (at == 0 && !self.top.ids.is_empty()).then(|| boundary(&self.top, true, press.clone(), cx));
        let below = self.under.get(&at).map(|place| boundary(place, false, press, cx));
        if above.is_none() && below.is_none() {
            return body.into_any_element();
        }
        let end = (at == self.last && below.is_some()).then_some(px(END_ROOM));
        let held = div().w_full().children(above).child(body).children(below);
        held.when_some(end, |held, room| held.pb(room)).into_any_element()
    }
}

/// The red line of a place, with its old lines when they are shown. `top` is the start of the document.
fn boundary(place: &PagePlace, top: bool, press: Press, cx: &App) -> AnyElement {
    let label = if place.open.is_empty() { "Show removed lines" } else { "Hide removed lines" };
    let (turns, id) = (place.turns(), place.ids.first().copied().unwrap_or_default());
    let pressed = move |_: &mut Window, cx: &mut App| turns.iter().for_each(|id| press(*id, cx));
    // The line lies on the boundary, half above the block or the piece's end. At the top of the document
    // nothing is above to lie in, so the area starts on the boundary.
    let above = if top { 0.0 } else { PRESS_ABOVE };
    let area = MarkArea {
        width: f32::from(px(PRESS_W)),
        height: f32::from(px(PRESS_H)),
        line_left: f32::from(px(MARGIN_LEFT)),
        line_top: f32::from(px(above - 1.0)),
        line_width: f32::from(px(LINE_W)),
    };
    let line = deleted_line(("page-deleted", id), label, area, pressed, cx);
    let line = div().absolute().left_0().top(px(-above)).child(line);
    let block = (!place.blocks.is_empty()).then(|| removed(&place.blocks, cx));
    div()
        .relative()
        .w_full()
        .min_h(screen_px(0.0))
        .children(block.map(|block| div().w_full().pl(px(EDGE)).child(block)))
        .child(line)
        .into_any_element()
}

/// What Copy takes of a place, and whether any of it was cut.
fn joined(blocks: &[(Shown, SharedString)]) -> (SharedString, bool) {
    let texts: Vec<&str> = blocks.iter().map(|(_, text)| text.as_ref()).collect();
    (texts.join("\n").into(), blocks.iter().any(|(shown, _)| shown.block.cut))
}

/// The removed lines in the page: a red bar, the text as it was written, and Copy.
fn removed(blocks: &[(Shown, SharedString)], cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let row = screen_px((f32::from(cx.theme().mono_font_size) * ROW).round());
    let mut rows = Vec::new();
    for (shown, _) in blocks {
        let lines = shown.block.lines.iter().take(shown.rows as usize);
        rows.extend(lines.map(|line| old_row(line.clone()).h(row).pl_4().opacity(shown.alpha)));
    }
    let first = blocks.first().map(|(shown, _)| (shown.old_start_line, shown.alpha));
    let (start, alpha) = first.unwrap_or_default();
    let (all, cut) = joined(blocks);
    let text = h_scroll(SharedString::from(format!("page-old-scroll:{start}")), div().flex().flex_col().pb(px(BAR_ROOM)).children(rows));
    let id = SharedString::from(format!("page-old-copy:{start}"));
    let label = if cut { "Copy the removed lines (only part of them was sent)" } else { "Copy the removed lines" };
    let copy = row_icon_button(id, Lucide::Copy, label, cx, move |_, _, cx| copy_text(all.to_string(), cx));
    // The block stands `EDGE` in already: the bar is in line with those of the pieces.
    let bar = div().absolute().left(px(MARGIN_LEFT - EDGE)).top(px(1.0)).bottom(px(1.0)).w(px(BAR_W)).rounded_full();
    let bar = bar.bg(t.status_danger).debug_selector(|| "old-bar".into());
    div()
        .debug_selector(|| "old-block".into())
        .relative()
        .w_full()
        .overflow_hidden()
        .rounded(px(RADIUS_SM))
        .bg(t.tone_danger.bg)
        .text_color(t.fg_muted)
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(cx.theme().mono_font_size)
        .child(text)
        .child(bar)
        .child(div().absolute().right_3().top_0().opacity(alpha).child(copy))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_takes_the_colour_of_its_lines() {
        let bar = |rows, tone| CodeBar { rows, tone };
        let bars = [bar(2..4, BarTone::Added), bar(8..9, BarTone::Changed), bar(9..10, BarTone::Added)];
        assert_eq!(tone(&bars, 0, 2), None);
        assert_eq!(tone(&bars, 0, 3), Some(BarTone::Added));
        assert_eq!(tone(&bars, 3, 6), Some(BarTone::Changed));
        assert_eq!(tone(&bars, 4, 4), None);
    }

    #[test]
    fn old_lines_stand_under_the_piece_that_holds_the_line_before_them() {
        let spans = [(0, 4), (4, 8), (12, 2)];
        assert_eq!([0, 1, 4, 5, 12, 13, 14].map(|row| under(&spans, row)), [None, Some(0), Some(0), Some(1), Some(1), Some(2), Some(2)]);
        assert_eq!(under(&[], 3), None);
    }

    #[test]
    fn copy_takes_every_block_of_a_place_and_says_when_any_was_cut() {
        let block = |text: &'static str, cut| {
            let block = crate::unfold::OldBlock::new(std::iter::once(text), cut);
            (Shown { old_start_line: 1, rows: block.rows(), block, alpha: 1.0 }, SharedString::from(text))
        };
        assert_eq!(joined(&[block("a", false), block("b", true)]), ("a\nb".into(), true));
        assert_eq!(joined(&[block("a", false), block("b", false)]), ("a\nb".into(), false));
    }

    #[test]
    fn a_boundary_is_one_place_with_the_old_lines_in_the_order_of_the_file() {
        let place = |id, row, open| Place { id, row, rows: 0, open };
        // Removed at the very top; a changed line inside the first piece and lines removed at its end.
        let places = [place(1, 0, false), place(3, 2, true), place(5, 4, false)];
        let (top, under) = boundaries(&[(0, 4), (4, 4)], &places, HashMap::new());
        assert_eq!(top.ids, [1]);
        assert_eq!(under.len(), 1);
        assert_eq!(under[&0].ids, [3, 5]);
        // A press closes what is open, and opens all when nothing is.
        assert_eq!(under[&0].turns(), [3]);
        assert_eq!(top.turns(), [1]);
    }
}
