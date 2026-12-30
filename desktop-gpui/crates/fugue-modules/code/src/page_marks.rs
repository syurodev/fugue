//! The changed-line marks of the reading view (FUG-496): a side bar by each piece with a changed
//! line, and the removed lines between pieces, where the red line is.
//!
//! Owner: the code module (FUG-496). Callers: the slot and its reading view.

use std::collections::HashMap;
use std::rc::Rc;

use fugue_docview::Piece;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, SharedString};
use gpui_component::ActiveTheme as _;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{copy_text, deleted_line, px, row_icon_button, screen_px, BarTone, CodeBar, Place, Tokens, RADIUS_SM};

use crate::unfold::Shown;

const BAR_W: f32 = 3.0;
/// The bar and the red line stand in the page's left margin.
const MARGIN_LEFT: f32 = 4.0;
const LINE_W: f32 = 10.0;
/// A row of removed text, in times the mono font's size.
const ROW: f32 = 1.5;

/// What a press on a red line does.
pub(crate) type Press = Rc<dyn Fn(u32, &mut App)>;

/// A place by one piece: before it, or after it when the lines were removed below it.
#[derive(Clone)]
pub(crate) struct PagePlace {
    pub id: u32,
    pub after: bool,
    pub open: bool,
    pub block: Option<(Shown, SharedString)>,
}

#[derive(Default)]
pub(crate) struct PageMarks {
    tones: HashMap<usize, BarTone>,
    places: HashMap<usize, Vec<PagePlace>>,
}

/// The piece a place stands by, and whether after it: the nearer end of the piece its line is in.
/// `spans` are the first line and the number of lines of each piece.
pub(crate) fn beside(spans: &[(u32, u32)], row: u32) -> (usize, bool) {
    let at = spans.partition_point(|span| span.0 <= row).saturating_sub(1);
    let Some(&(line, lines)) = spans.get(at) else { return (0, false) };
    match row.saturating_sub(line) * 2 > lines {
        true if at + 1 < spans.len() => (at + 1, false),
        true => (at, true),
        false => (at, false),
    }
}

/// The colour of a piece: changed if any line of it is, else added.
pub(crate) fn tone(bars: &[CodeBar], line: u32, lines: u32) -> Option<BarTone> {
    let (from, to) = (line as usize, (line + lines.max(1)) as usize);
    let mut held = bars.iter().filter(|bar| bar.rows.start < to && bar.rows.end > from).map(|bar| bar.tone);
    let first = held.next()?;
    Some(if first == BarTone::Changed || held.any(|tone| tone == BarTone::Changed) { BarTone::Changed } else { BarTone::Added })
}

impl PageMarks {
    pub(crate) fn new(pieces: &[Piece], bars: &[CodeBar], places: &[Place], blocks: HashMap<u32, (Shown, SharedString)>) -> Self {
        let mut blocks = blocks;
        let tones = pieces.iter().enumerate().filter_map(|(at, piece)| Some((at, tone(bars, piece.line, piece.lines)?))).collect();
        let mut by_piece: HashMap<usize, Vec<PagePlace>> = HashMap::new();
        let spans: Vec<(u32, u32)> = pieces.iter().map(|piece| (piece.line, piece.lines)).collect();
        for place in places {
            let (at, after) = beside(&spans, u32::try_from(place.row).unwrap_or(u32::MAX));
            let block = blocks.remove(&place.id).filter(|(shown, _)| shown.rows > 0);
            by_piece.entry(at).or_default().push(PagePlace { id: place.id, after, open: place.open, block });
        }
        Self { tones, places: by_piece }
    }

    /// Puts the marks of piece `at` round `body`. `press` hears a red line.
    pub(crate) fn around(&self, at: usize, body: AnyElement, press: Press, cx: &App) -> AnyElement {
        let t = Tokens::of(cx);
        let tone = self.tones.get(&at).map(|tone| match tone {
            BarTone::Added => t.status_success,
            BarTone::Changed => t.status_warning,
        });
        let bar =
            tone.map(|color| div().absolute().left(px(MARGIN_LEFT)).top(px(2.0)).bottom(px(2.0)).w(px(BAR_W)).rounded_full().bg(color));
        let body = div().relative().w_full().child(body).children(bar);
        let Some(places) = self.places.get(&at) else { return body.into_any_element() };
        let drawn = |place: &PagePlace| {
            let label = if place.open { "Hide removed lines" } else { "Show removed lines" };
            let (press, id) = (press.clone(), place.id);
            let line = deleted_line(("page-deleted", id), label, f32::from(px(LINE_W)), f32::from(px(3.0)), move |_, cx| press(id, cx), cx);
            // On the boundary: half above the block or the piece's end.
            let line = div().absolute().left(px(MARGIN_LEFT)).top(px(-4.0)).child(line);
            let block = place.block.as_ref().map(|(shown, text)| removed(shown, text.clone(), cx));
            div().relative().w_full().min_h(screen_px(0.0)).children(block).child(line)
        };
        let before = places.iter().filter(|place| !place.after).map(drawn);
        let after = places.iter().filter(|place| place.after).map(drawn);
        div().w_full().children(before).child(body).children(after).into_any_element()
    }
}

/// The removed lines in the page: a red bar, the text as it was written, and Copy.
fn removed(shown: &Shown, old_text: SharedString, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let row = screen_px((f32::from(cx.theme().mono_font_size) * ROW).round());
    let rows = shown.block.lines.iter().take(shown.rows as usize);
    let rows = rows.map(|line| div().h(row).flex().items_center().whitespace_nowrap().child(line.clone()));
    let text = div().pl_4().pr_8().opacity(shown.alpha).children(rows);
    let id = SharedString::from(format!("page-old-copy:{}", shown.old_start_line));
    let label = if shown.block.cut { "Copy the removed lines (only part of them was sent)" } else { "Copy the removed lines" };
    let copy = row_icon_button(id, Lucide::Copy, label, cx, move |_, _, cx| copy_text(old_text.to_string(), cx));
    let bar = div().absolute().left(px(MARGIN_LEFT)).top(px(1.0)).bottom(px(1.0)).w(px(BAR_W)).rounded_full().bg(t.status_danger);
    div()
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
        .child(div().absolute().right_3().top_0().opacity(shown.alpha).child(copy))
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
    fn removed_lines_stand_by_the_nearer_end_of_their_piece() {
        let spans = [(0, 4), (4, 8), (12, 2)];
        assert_eq!(
            [0, 2, 3, 4, 8, 9].map(|row| beside(&spans, row)),
            [(0, false), (0, false), (1, false), (1, false), (1, false), (2, false)]
        );
        // Removed below the last line.
        assert_eq!(beside(&spans, 14), (2, true));
        assert_eq!(beside(&[], 3), (0, false));
    }
}
