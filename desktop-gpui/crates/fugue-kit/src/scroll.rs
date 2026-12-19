//! A vertical scroll area with a scrollbar (FUG-416). A bare `overflow_y_scroll` draws no bar, so a box that is cut at its
//! height shows nothing about what lies below; this one draws the platform's scrollbar (the Kit theme's mode).
//!
//! Owner: the Kit layer. Callers: `fugue-module-session`.

use gpui::prelude::*;
use gpui::{div, Div, ElementId, Pixels, Stateful};
use gpui_component::scroll::{Scrollable, ScrollableElement as _};

/// A column that grows with its content up to `max_h`, then scrolls with a scrollbar. `id` must be unique among the areas
/// drawn together: the scroll position is kept under it.
pub fn scroll_y(id: impl Into<ElementId>, max_h: Pixels) -> Scrollable<Stateful<Div>> {
    let id: ElementId = id.into();
    let bar = ElementId::from((id.clone(), "scrollbar"));
    div().id(id).max_h(max_h).overflow_y_scrollbar().id(bar)
}
