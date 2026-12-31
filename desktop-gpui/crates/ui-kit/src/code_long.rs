//! The colours of a line the Kit hands to no highlighter: one over `KIT_LINE` bytes (gpui-base 1.2.0,
//! `input/base/element.rs:121`, `MAX_HIGHLIGHT_LINE_LENGTH`; look at it again when the Kit is upgraded). The Kit
//! still draws decorations on such a line, so a line that is that long only because of the base64 in it gets its
//! colours as decorations (FUG-719). A line of long code stays plain.

use std::ops::Range;

use gpui::HighlightStyle;
use gpui_base::input::{HighlightStyleResolver, TextDecoration};

use crate::code_cut::Cut;
use crate::code_spans::Spans;

/// The longest line the Kit colours.
const KIT_LINE: usize = 10_000;
/// The lines of one file that get decorations, and the decorations of one file: every frame goes over all of them.
const MAX_LINES: usize = 32;
const MAX_MARKS: usize = 4_000;

/// The lines of `text` over the Kit's bound that are under it once `cut`.
pub(crate) fn long_lines(text: &str, cut: &Cut<'_>) -> Vec<Range<usize>> {
    let mut at = 0;
    let lines = text.split('\n').map(|line| {
        let from = at;
        at += line.len() + 1;
        from..from + line.len()
    });
    let long = lines.filter(|line| line.len() > KIT_LINE && cut.part(line.clone()).len() <= KIT_LINE);
    long.take(MAX_LINES).collect()
}

/// The decorations of those of `lines` that end by `until`, in the colours `theme` has now.
pub(crate) fn marks(
    lines: &[Range<usize>],
    spans: &Spans,
    cut: &Cut<'_>,
    until: usize,
    theme: &dyn HighlightStyleResolver,
) -> Vec<TextDecoration> {
    let shown = lines.iter().take_while(|line| line.end <= until);
    let styles = shown.flat_map(|line| cut.spread(spans.styles(cut.part(line.clone()), theme), line.clone()));
    let coloured = styles.filter(|(_, style)| *style != HighlightStyle::default());
    coloured.map(|(range, style)| TextDecoration::new(range, style)).take(MAX_MARKS).collect()
}

#[cfg(test)]
#[path = "code_long_tests.rs"]
mod tests;
