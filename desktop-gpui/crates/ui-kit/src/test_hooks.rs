//! What a test of another crate can ask of what was drawn, and what it can do to a draw (FUG-718).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use gpui::{ElementId, HighlightStyle, Hsla};

use crate::data_grid::DataGrid;
use crate::data_grid_source::GridSource;

thread_local! {
    /// By id of a `plain_text`: how many colours it had at its last draw.
    static DRAWN: RefCell<HashMap<String, usize>> = RefCell::default();
}

pub(crate) fn note_drawn(id: &ElementId, highlights: &[(Range<usize>, HighlightStyle)]) {
    let mut colours: Vec<Hsla> = Vec::new();
    for colour in highlights.iter().filter_map(|(_, style)| style.color) {
        if !colours.contains(&colour) {
            colours.push(colour);
        }
    }
    DRAWN.with(|drawn| drawn.borrow_mut().insert(id.to_string(), colours.len()));
}

/// How many colours the `plain_text` named `id` had when it was last drawn; `None` if it never was.
pub fn drawn_colours(id: &str) -> Option<usize> {
    DRAWN.with(|drawn| drawn.borrow().get(id).copied())
}

/// Leaves the current draw no time to parse in.
pub fn spend_draw_budget() {
    crate::code_colors::spend_draw_budget();
}

/// The width of a data grid's column, in design pixels.
pub fn column_width<S: GridSource>(grid: &DataGrid<S>, col: usize) -> Option<f32> {
    grid.model.widths().get(col).copied()
}
