//! The colours of code a caller draws itself, such as a tool's card (FUG-718).

use std::ops::Range;

use gpui::{App, HighlightStyle};
use gpui_component::ActiveTheme as _;

use crate::code_colors::card_colours;
use crate::draw_end::DrawEnd;

/// The colours of `code`, a whole text, read as `grammar` (`grammar_of_file`, `grammar_of_tag`), under the bounds and
/// the budgets of a Markdown code block: none when it may not be parsed. `None` when the draw had no time for it: the
/// caller keeps nothing and asks again at a later draw.
pub fn code_highlights(grammar: &str, code: &str, cx: &App) -> Option<Vec<(Range<usize>, HighlightStyle)>> {
    let styles = card_colours(grammar, code, &cx.theme().highlight_theme);
    // The draw's share starts again after it, also when no Markdown block was drawn.
    if let Some(draw) = cx.try_global::<DrawEnd>() {
        draw.ask();
    }
    styles
}
