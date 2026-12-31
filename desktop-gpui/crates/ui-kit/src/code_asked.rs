//! The colours of code a caller draws itself, such as a tool's card (FUG-718).

use std::ops::Range;

use gpui::{App, HighlightStyle};
use gpui_component::ActiveTheme as _;

use crate::code_colors::colours;
use crate::draw_end::DrawEnd;

/// The colours of `code` read as `grammar` (`grammar_of_file`, `grammar_of_tag`), under the bounds, the budgets and
/// the memory of a Markdown code block: none when the text may not be parsed or the draw has had its share.
pub fn code_highlights(grammar: &str, code: &str, cx: &App) -> Vec<(Range<usize>, HighlightStyle)> {
    let styles = colours(grammar, code, &cx.theme().highlight_theme);
    // The draw's share starts again after it, also when no Markdown block was drawn.
    if let Some(draw) = cx.try_global::<DrawEnd>() {
        draw.ask();
    }
    styles
}
