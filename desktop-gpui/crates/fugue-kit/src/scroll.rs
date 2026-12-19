//! A vertical scroll area with a scrollbar (FUG-416). A bare `overflow_y_scroll` draws no bar, so a box that is cut at its
//! height shows nothing about what lies below; this one draws a scrollbar, and the Kit theme keeps it visible at rest (`ScrollbarMode::Always`: gpui-component has no
//! per-area mode, and its default hides the bar until hover on Linux). The area is as tall as its content up to `max_h`.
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
    div().id(id).h_auto().max_h(max_h).overflow_y_scrollbar().id(bar)
}
