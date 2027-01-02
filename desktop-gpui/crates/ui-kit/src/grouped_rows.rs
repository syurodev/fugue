//! Rows that belong together as one block (FUG-732): a hairline around them with the four outer corners rounded, and one
//! hairline between two rows. The block is the Kit's outlined `GroupBox`, with no fill.
//!
//! Owner: the Kit layer. Callers: `change_table.rs`.

use gpui::prelude::*;
use gpui::{App, ElementId, StyleRefinement};
use gpui_component::group_box::{GroupBox, GroupBoxVariants as _};

use crate::px;
use crate::theme::{Tokens, RADIUS_CONTROL};

/// `rows` in one block. `id` must be unique among the blocks drawn together. A row keeps its own padding.
pub fn grouped_rows<R: Styled + IntoElement>(id: impl Into<ElementId>, rows: impl IntoIterator<Item = R>, cx: &App) -> GroupBox {
    let edge = Tokens::of(cx).border_subtle;
    let mut rows = rows.into_iter().peekable();
    let mut divided = Vec::new();
    while let Some(row) = rows.next() {
        divided.push(if rows.peek().is_some() { row.border_b_1().border_color(edge) } else { row });
    }
    // One step smaller than the radius of the card it stands in.
    let content = StyleRefinement::default().p_0().gap_0().rounded(px(RADIUS_CONTROL)).border_color(edge);
    GroupBox::new().id(id).outline().content_style(content).children(divided)
}
