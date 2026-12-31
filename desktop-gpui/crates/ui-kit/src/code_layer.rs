//! The changed-line marks on the code view (FUG-496): the tint of the rows, the blank rows the
//! editor makes for removed lines, and the layer drawn over it with the side bars, the red lines
//! and the old lines. The layer is laid out after the editor in the same frame, so it never lags a
//! scroll.
//!
//! Owner: the Kit layer. Callers: the Code module.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{canvas, point, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, Entity, Hsla, Pixels, Window};
use gpui_component::input::{EditorState, RopeExt as _, Spacer, SpacerProvider};
use gpui_component::ActiveTheme as _;

use crate::code_bars::{code_bar_layer, deleted_line, deleted_place, CodeBar, CodeTints, MarkArea, DELETED_HIT_H};
use crate::code_jump::Rest;
use crate::code_rows::{held_scroll, line_at, rows_before, sums, Place};
use crate::code_view::CodeText;
use crate::code_view::Placing;
use crate::px;
use crate::theme::Tokens;

/// The Kit's gutter right of the line numbers: the margin and the column of the fold marks.
const NUMBER_TO_TEXT: f32 = 24.0;
/// The side bar, right of the numbers.
const NUMBER_TO_BAR: f32 = 10.0;
/// The fewest digits the gutter has room for.
const DIGITS: usize = 3;

/// The part of an open block that is in view, in screen pixels from the block's own corner.
pub struct BlockAt {
    pub id: u32,
    /// The old rows to draw, the first of them `from` rows below the top of the block.
    pub from: u32,
    pub to: u32,
    pub row_height: f32,
    pub number_right: f32,
    pub bar_left: f32,
    /// Where the code's text starts, scrolled sideways as the code is.
    pub text_left: f32,
    /// Where the text area starts: old text scrolled past it is cut off there.
    pub gutter: f32,
    pub width: f32,
}

type DrawBlock = dyn Fn(&BlockAt, &mut Window, &mut App) -> AnyElement;
type Press = dyn Fn(u32, &mut Window, &mut App);

/// What draws an open block, and what hears a press on a red line.
#[derive(Clone)]
pub struct MarkHandlers {
    pub block: Rc<DrawBlock>,
    pub press: Rc<Press>,
}

/// The marks of the text in the editor.
#[derive(Clone, Default)]
pub(crate) struct Marked {
    pub(crate) bars: Rc<[CodeBar]>,
    pub(crate) places: Rc<[Place]>,
    /// `code_rows::sums` of the places.
    sums: Rc<[u32]>,
    /// The colour the editor was last given for the blank rows: it keeps what it was told until it is
    /// told to ask again, as after a change of theme.
    blank: Rc<Cell<Option<Hsla>>>,
}

struct Blank(Vec<(usize, bool, usize)>, Rc<Cell<Option<Hsla>>>);

impl SpacerProvider for Blank {
    fn spacers(&self, lines: std::ops::Range<usize>, cx: &App) -> Vec<Spacer> {
        let tint = Tokens::of(cx).tone_danger.bg;
        self.1.set(Some(tint));
        let held = self.0.iter().filter(|(line, ..)| lines.contains(line));
        let spacers = held.map(|&(line, above, rows)| if above { Spacer::above(line, rows) } else { Spacer::below(line, rows) });
        spacers.map(|spacer| spacer.with_background(tint)).collect()
    }
}

impl CodeText {
    /// Takes the marks of the text now in the editor, as they stand this frame. Call each time the
    /// view is drawn: what has not changed costs a comparison. What is looked at stays still while a
    /// block above it grows or shrinks.
    pub fn set_marks(&mut self, bars: Rc<[CodeBar]>, places: Vec<Place>, cx: &mut App) {
        if !Rc::ptr_eq(&self.marked.bars, &bars) {
            let tints = Rc::new(CodeTints(bars.clone()));
            match &self.tints {
                Some(held) => held.set_provider(tints, cx),
                None => self.tints = Some(self.state.update(cx, |state, cx| state.create_line_decorations_collection(tints, cx))),
            }
            self.marked.bars = bars;
        }
        if *self.marked.places == *places {
            if self.marked.blank.get().is_some_and(|given| given != Tokens::of(cx).tone_danger.bg) {
                self.state.update(cx, |state, cx| state.refresh_spacers(cx));
            }
            return;
        }
        self.marked.sums = sums(&places).into();
        let was = std::mem::replace(&mut self.marked.places, places.into());
        // Where a jump under way is bound stands lower or higher with the blank rows above it.
        let (bound, _) = self.goal.get();
        self.goal.set((bound, self.row_of_line(bound)));
        let places = self.marked.places.clone();
        let blank = self.marked.blank.clone();
        let (rest, shifted) = (self.rest.clone(), self.shifted.clone());
        // A text just put in is not laid out yet: the editor's offset is still the old one, and where the view is
        // going is known by its line, which the new places may have moved.
        let placing = self.placing.get().map(|placing| {
            let at = self.row_of_line(placing.line);
            self.placing.set(Some(Placing { at, ..placing }));
            placing.row * at as f32
        });
        self.state.update(cx, |state, cx| {
            let lines = state.text().lines_len();
            if let Some(y) = placing {
                let x = state.scroll_offset().x;
                state.set_scroll_offset(point(x, -y), cx);
            } else if let Some(row) = state.line_height().map(f32::from) {
                let scroll = state.scroll_offset();
                let y = held_scroll(f32::from(scroll.y), row, &was, &places);
                if y != f32::from(scroll.y) {
                    state.set_scroll_offset(point(scroll.x, gpui::px(y)), cx);
                    shifted.set(shifted.get() + y - f32::from(scroll.y));
                    // What is looked at is where it was: not a scroll by the person.
                    if rest.get() == Rest::At(scroll.y) {
                        rest.set(Rest::At(gpui::px(y)));
                    }
                }
            }
            let open = places.iter().filter(|place| place.rows > 0);
            let spacers = open.map(|place| match place.row {
                0 => (0, true, place.rows as usize),
                row => (row.min(lines) - 1, false, place.rows as usize),
            });
            state.set_spacer_provider(Some(Rc::new(Blank(spacers.collect(), blank))), cx);
        });
    }

    #[cfg(test)]
    pub(crate) fn blank_colour(&self) -> Option<Hsla> {
        self.marked.blank.get()
    }

    /// The layer over the editor. It is to be a later child of the box that holds `view`.
    pub fn marks_layer(&self, handlers: MarkHandlers) -> impl IntoElement {
        let (state, marked) = (self.state.clone(), self.marked.clone());
        let prepaint = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            // Under the text area only: the editor's find bar stands above it in the same box.
            let area = bounds.intersect(&state.read(cx).input_bounds());
            let laid =
                window.with_content_mask(Some(ContentMask { bounds: area }), |window| lay(&state, &marked, &handlers, bounds, window, cx));
            (area, laid)
        };
        let paint = |_, (area, mut laid): (Bounds<Pixels>, Vec<AnyElement>), window: &mut Window, cx: &mut App| {
            window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                for element in &mut laid {
                    element.paint(window, cx);
                }
            });
        };
        canvas(prepaint, paint).absolute().top_0().left_0().size_full()
    }

    /// The buffer line at content row `row`, which counts the blank rows too.
    pub(crate) fn line_of_row(&self, row: u32) -> u32 {
        line_at(&self.marked.places, row)
    }

    /// The content row of buffer line `line`.
    pub(crate) fn row_of_line(&self, line: u32) -> u32 {
        line.saturating_add(rows_before(&self.marked.places, &self.marked.sums, line as usize))
    }
}

/// Builds and places what the layer draws, from the editor's layout of this frame.
fn lay(
    state: &Entity<EditorState>,
    marked: &Marked,
    handlers: &MarkHandlers,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    if marked.bars.is_empty() && marked.places.is_empty() {
        return Vec::new();
    }
    let held = state.read(cx);
    let (Some(row_h), Some(range)) = (held.line_height().map(f32::from), held.visible_row_range()) else { return Vec::new() };
    let seen: Vec<(usize, f32)> =
        range.filter_map(|row| held.row_bounds(row).map(|at| (row, f32::from(at.origin.y - bounds.origin.y)))).collect();
    let (Some(&first), Some(&last)) = (seen.first(), seen.last()) else { return Vec::new() };
    let places = &marked.places;
    let before = |row: usize| rows_before(places, &marked.sums, row) as f32;
    // Where a row starts in the view. A row out of view is counted from the nearest in it; a folded
    // one has no height.
    let top = |row: usize| match seen.binary_search_by_key(&row, |at| at.0) {
        Ok(at) => seen[at].1,
        Err(0) => first.1 - ((first.0 - row) as f32 + before(first.0) - before(row)) * row_h,
        Err(at) if at == seen.len() => last.1 + ((row - last.0) as f32 + before(row) - before(last.0)) * row_h,
        Err(at) => seen[at - 1].1 + row_h,
    };
    let height = f32::from(bounds.size.height);
    let width = f32::from(bounds.size.width);
    // Where the text area starts in the view.
    let head = f32::from(held.input_bounds().origin.y - bounds.origin.y).max(0.0);
    // The editor keeps a margin left of its gutter.
    let left = f32::from(held.input_bounds().origin.x - bounds.origin.x);
    let gutter = left + f32::from(held.line_number_width());
    let (family, mono) = (cx.theme().mono_font_family.clone(), cx.theme().mono_font_size);
    let scroll_x = f32::from(held.scroll_offset().x);
    let digits = held.text().lines_len().to_string().len().max(DIGITS);
    let advance = {
        let font = window.text_system().resolve_font(&gpui::font(family));
        let advance = window.text_system().advance(font, mono, '0');
        advance.map_or(0.0, |advance| f32::from(advance.width))
    };
    let number_right = (gutter - NUMBER_TO_TEXT).max(0.0);
    let bar_left = number_right + f32::from(px(NUMBER_TO_BAR));
    let number_w = advance * digits as f32;

    let mut drawn: Vec<(AnyElement, f32, f32, f32)> = Vec::new();
    let from = marked.bars.partition_point(|bar| bar.rows.end + 1 < first.0);
    let to = marked.bars.partition_point(|bar| bar.rows.start <= last.0 + 1);
    // Only the places at the rows in view: a block stands by the line before or after it.
    let seen_from = places.partition_point(|place| place.row < first.0);
    let seen_to = places.partition_point(|place| place.row <= last.0 + 2);
    let places = &places[seen_from..seen_to.max(seen_from)];
    let opened: Vec<usize> = places.iter().filter(|place| place.rows > 0).map(|place| place.row).collect();
    // A fold keeps its first and last line: what stands by a line between them is hidden with it.
    let folds = held.display_map().folded_ranges().to_vec();
    let fold_over = |row: usize| folds.iter().find(|fold| row > fold.start_line && row < fold.end_line);
    let hidden = |row: usize| fold_over(row).is_some();
    // A hidden row stands where the next row in view does: a bar must not start or end on one.
    let shown: Vec<CodeBar> = marked.bars[from..to.max(from)]
        .iter()
        .map(|bar| {
            let mut rows = bar.rows.clone();
            while let Some(fold) = fold_over(rows.start).filter(|_| !rows.is_empty()) {
                rows.start = fold.end_line;
            }
            while let Some(fold) = rows.end.checked_sub(1).filter(|_| !rows.is_empty()).and_then(fold_over) {
                rows.end = fold.start_line + 1;
            }
            CodeBar { rows, tone: bar.tone }
        })
        .collect();
    for (bar, at) in code_bar_layer(&shown, &opened, row_h, top, cx) {
        drawn.push((bar.into_any_element(), bar_left, at, width));
    }
    let lines = held.text().lines_len();
    for place in places.iter() {
        // The line the blank rows stand under, or above at the start of the file.
        let by = place.row.min(lines).saturating_sub(1);
        if hidden(by) {
            continue;
        }
        // The top of the block, which is where the red line stays. Under a line that heads a fold, the next row in
        // view is far down: the block is right under its own line.
        let at = if hidden(place.row) { top(by) + row_h } else { top(place.row) - place.rows as f32 * row_h };
        let bottom = at + place.rows as f32 * row_h;
        if place.rows > 0 && bottom > head && at < height {
            let from = (-at / row_h).floor().max(0.0) as u32;
            let to = (((height - at) / row_h).ceil().max(0.0) as u32).min(place.rows);
            let block =
                BlockAt { id: place.id, from, to, row_height: row_h, number_right, bar_left, text_left: gutter + scroll_x, gutter, width };
            drawn.push(((handlers.block)(&block, window, cx), 0.0, at, width));
        }
        if at >= head && at <= height {
            let (area_top, inset) = deleted_place(at - head, height - head, f32::from(px(DELETED_HIT_H)), f32::from(px(2.0)));
            let area_top = head + area_top;
            let label = if place.open { "Hide removed lines" } else { "Show removed lines" };
            let (press, id) = (handlers.press.clone(), place.id);
            // The digits' width is the whole number column: the fold chevron and the text are right of it.
            let area =
                MarkArea { width: number_w, height: f32::from(px(DELETED_HIT_H)), line_left: 0.0, line_top: inset, line_width: number_w };
            let line = deleted_line(("code-deleted", id), label, area, move |window, cx| press(id, window, cx), cx);
            drawn.push((line.into_any_element(), number_right - number_w, area_top, number_w));
        }
    }
    let laid = drawn.into_iter().map(|(mut element, x, y, w)| {
        let origin = bounds.origin + point(gpui::px(x), gpui::px(y));
        let room = size(AvailableSpace::Definite(gpui::px(w)), AvailableSpace::MinContent);
        element.prepaint_as_root(origin, room, window, cx);
        element
    });
    laid.collect()
}
