//! A block that scrolls sideways inside its card (FUG-441). Monospace lines are never wrapped: the content takes the width of
//! its widest line (at least the card's), the card clips it, and one horizontal scrollbar sits over the bottom edge.
//!
//! Only horizontal input moves it: a trackpad swipe, a horizontal wheel, or shift with the vertical wheel. A plain vertical
//! wheel is not taken, so it keeps scrolling the transcript. The bar overlays the content, so the block's height does not
//! depend on whether it overflows (the transcript measures row heights once). Callers leave a strip at the bottom of the
//! content for the bar.
//!
//! Owner: the Kit layer. Callers: `fugue-module-session`, `fugue-module-code`.

use crate::px;
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Axis, ElementId, IntoElement, ScrollHandle, Window};
use gpui_component::scroll::{ScrollableMask, Scrollbar};

#[derive(IntoElement)]
pub struct HScroll {
    id: ElementId,
    content: AnyElement,
    handle: Option<ScrollHandle>,
    bar: bool,
}

/// Wraps `content` (lines that do not wrap) in a horizontal scroll area. `id` must be unique among the areas drawn together:
/// the scroll position is kept under it.
pub fn h_scroll(id: impl Into<ElementId>, content: impl IntoElement) -> HScroll {
    HScroll { id: id.into(), content: content.into_any_element(), handle: None, bar: true }
}

impl HScroll {
    /// Draws no scrollbar: for a strip that shows in another way that it goes on.
    pub fn bare(mut self) -> Self {
        self.bar = false;
        self
    }

    /// Scrolls with the caller's handle, so that the caller can bring a part into view.
    pub fn handle(mut self, handle: ScrollHandle) -> Self {
        self.handle = Some(handle);
        self
    }
}

impl RenderOnce for HScroll {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = match self.handle {
            Some(handle) => handle,
            None => window.use_keyed_state((self.id.clone(), "handle"), cx, |_, _| ScrollHandle::default()).read(cx).clone(),
        };
        let shift_handle = handle.clone();
        // The mask and the bar are siblings of the scrolled element, so they stay on the viewport while the content moves.
        div()
            .id((self.id.clone(), "area"))
            .w_full()
            .min_w_0()
            .relative()
            .on_scroll(move |event, window, cx| {
                // Shift with the vertical wheel reads as a sideways step; the mask handles real horizontal deltas.
                if !event.modifiers.shift {
                    return;
                }
                let delta = event.delta.pixel_delta(window.line_height());
                if delta.x != px(0.0) || delta.y == px(0.0) {
                    return;
                }
                let step = delta.y;
                let max = (shift_handle.max_offset().x).max(px(0.0));
                let mut offset = shift_handle.offset();
                let next = (offset.x + step).clamp(-max, px(0.0));
                if next != offset.x {
                    offset.x = next;
                    shift_handle.set_offset(offset);
                    window.refresh();
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .id((self.id.clone(), "viewport"))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .overflow_hidden()
                    .track_scroll(&handle)
                    .child(div().flex_none().min_w_full().child(self.content)),
            )
            .child(ScrollableMask::new(Axis::Horizontal, &handle).id(self.id.clone()))
            .children(self.bar.then(|| div().absolute().inset_0().child(Scrollbar::horizontal(&handle))))
    }
}
