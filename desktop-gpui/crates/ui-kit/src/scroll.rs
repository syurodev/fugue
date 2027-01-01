//! A vertical scroll area with a scrollbar (FUG-416). A bare `overflow_y_scroll` draws no bar, so a box that is cut at its
//! height shows nothing about what lies below; this one draws a scrollbar, and the Kit theme keeps it visible at rest (`ScrollbarMode::Always`: gpui-component has no
//! per-area mode, and its default hides the bar until hover on Linux). The area is as tall as its content up to `max_h`.
//!
//! Owner: the Kit layer. Callers: `fugue-module-session`, `fugue-module-database`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{canvas, div, AnyElement, Div, ElementId, Pixels, ScrollHandle, Stateful};
use gpui_component::scroll::ScrollbarHandle;
use gpui_component::scroll::{Scrollable, ScrollableElement as _};

/// A column that grows with its content up to `max_h`, then scrolls with a scrollbar. `id` must be unique among the areas
/// drawn together: the scroll position is kept under it.
pub fn scroll_y(id: impl Into<ElementId>, max_h: Pixels) -> Scrollable<Stateful<Div>> {
    let id: ElementId = id.into();
    let bar = ElementId::from((id.clone(), "scrollbar"));
    div().id(id).h_auto().max_h(max_h).overflow_y_scrollbar().id(bar)
}

/// `area`, a box that scrolls under `handle`, with the same scrollbar beside it: for a caller that has to move the
/// scroll itself (to bring the focused item into view).
pub fn scrollbar_for<H: ScrollbarHandle + Clone>(area: impl IntoElement, handle: &H) -> Div {
    div().relative().w_full().child(area).vertical_scrollbar(handle)
}

/// Laid over a thing in the scroll area of `handle`: when `wanted` is set, scrolls until the thing is in view, its
/// top first when it is taller than the area, and clears `wanted`.
pub fn bring_into_view(handle: ScrollHandle, wanted: Rc<Cell<bool>>) -> impl IntoElement {
    let seek = move |bounds: gpui::Bounds<Pixels>, window: &mut gpui::Window, _: &mut gpui::App| {
        if !wanted.replace(false) {
            return;
        }
        let view = handle.bounds();
        let mut offset = handle.offset();
        if bounds.top() < view.top() {
            offset.y += view.top() - bounds.top();
        } else if bounds.bottom() > view.bottom() {
            offset.y -= (bounds.bottom() - view.bottom()).min(bounds.top() - view.top());
        } else {
            return;
        }
        handle.set_offset(offset);
        window.on_next_frame(|window, _| window.refresh());
    };
    canvas(seek, |_, _, _, _| {}).absolute().top_0().left_0().size_full()
}

/// `child` in the middle of the area it fills. When it is taller than the area (a short slot, a large text size) it
/// starts at the top and scrolls: centring with `justify_center` would cut it at both ends, out of reach.
pub fn centered_scroll(id: impl Into<ElementId>, child: impl IntoElement) -> AnyElement {
    let id: ElementId = id.into();
    let bar = ElementId::from((id.clone(), "scrollbar"));
    let area = div().id(id).size_full().flex().flex_col().overflow_y_scrollbar().id(bar);
    area.child(div().w_full().flex_shrink_0().my_auto().flex().flex_col().items_center().child(child)).into_any_element()
}
