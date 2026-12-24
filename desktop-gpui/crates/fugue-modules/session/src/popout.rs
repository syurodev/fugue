//! A panel or menu that grows out of a chip and shrinks back into it (FUG-578): the card's mechanism (`card_shell.rs`:
//! the morph, the focus trap, the press outside, Escape) without a card's pills and rows. The owner draws the content at
//! its final size once; the growing surface uncovers it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, point, size, AnyElement, App, Bounds, BoxShadow, Context, Div, FocusHandle, MouseDownEvent, Pixels,
    ScrollHandle, Stateful, Window,
};
use gpui_component::FocusTrapElement;

use ui_kit::{content_alpha, morph_bounds, px, screen_px, shape_at, surface_alpha, Morph, Tokens, RADIUS_CONTROL, RADIUS_PANEL};

/// The key context of an open panel; Escape and the arrows are bound in it.
pub(crate) const KEY_CONTEXT: &str = "ComposerPanel";

/// How far the panel stays from the edges of the window, and from the composer it stands over.
pub(crate) const MARGIN: f32 = 8.0;
/// Room kept at the top of the window for the title bar.
const TOP_RESERVE: f32 = 48.0;
/// With less than this free above the composer, the panel covers it.
const MIN_ROOM: f32 = 300.0;
/// How long a panel takes to open and to close.
const DURATION_MS: (u64, u64) = (300, 220);

pub(crate) struct Popout {
    pub(crate) open: bool,
    morph: Morph,
    /// Where the chip was last drawn, in the window.
    pub(crate) anchor: Rc<Cell<Bounds<Pixels>>>,
    /// Holds the keyboard of the panel; everything inside is in its subtree.
    pub(crate) focus: FocusHandle,
    /// The scroll of a menu taller than its room, so the arrows' row can be brought into view.
    pub(crate) scroll: ScrollHandle,
}

impl Popout {
    pub(crate) fn new(cx: &mut App) -> Self {
        let morph = Morph::lasting(DURATION_MS.0, DURATION_MS.1);
        Self { open: false, morph, anchor: Rc::default(), focus: cx.focus_handle(), scroll: ScrollHandle::new() }
    }

    /// The linear progress this frame. Called on every render, open or not.
    pub(crate) fn progress(&self, window: &mut Window, cx: &mut App) -> f32 {
        self.morph.progress(self.open, window, cx)
    }

    /// Gone at once, with no animation: what it belongs to left.
    pub(crate) fn shut(&mut self, cx: &mut App) {
        let anchor = self.anchor.clone();
        let focus = self.focus.clone();
        *self = Self::new(cx);
        self.anchor = anchor;
        self.focus = focus;
    }
}

/// Where a panel of `width` and natural height `height` stands that wants its left edge at `left` and its bottom at
/// `above`: there, held inside the window, or lower, over what is under it, when there is under `MIN_ROOM` free above.
pub(crate) fn place(left: Pixels, above: Pixels, viewport: gpui::Size<Pixels>, width: Pixels, height: Pixels) -> Bounds<Pixels> {
    let margin = px(MARGIN);
    let top = px(TOP_RESERVE);
    let left = left.min(viewport.width - width - margin).max(margin);
    let room = above - top;
    let (height, bottom) = if room >= height.min(px(MIN_ROOM)) {
        (height.min(room), above)
    } else {
        let height = height.min(viewport.height - top - margin);
        (height, above.max(top + height).min(viewport.height - margin))
    };
    Bounds::new(point(left, bottom - height), size(width, height))
}

/// What one popout draws this frame.
pub(crate) struct Paint {
    pub(crate) id: &'static str,
    pub(crate) u: f32,
    /// Where it stands when open.
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) content: Div,
}

/// The surface of a panel at progress `u`: no border, the panel's fill and a soft shadow, grown from `anchor` to
/// `bounds`. `content` is laid out once at its final place and the growing surface uncovers it.
pub(crate) fn grown(id: &'static str, anchor: Bounds<Pixels>, bounds: Bounds<Pixels>, u: f32, content: Div, cx: &App) -> Stateful<Div> {
    let shape_u = shape_at(u, cx);
    let shape = morph_bounds(anchor, bounds, shape_u);
    let t = Tokens::of(cx);
    let (surface, mut shade) = (t.panel_fill, t.shadow);
    shade.a *= u;
    let lift = BoxShadow { color: shade, offset: point(px(0.0), px(8.0)), blur_radius: px(24.0), spread_radius: px(0.0), inset: false };
    let eased = ui_kit::ease_in_out(shape_u);
    let radius = px(RADIUS_CONTROL) * (1.0 - eased) + px(RADIUS_PANEL) * eased;
    let content = div()
        .absolute()
        .left(bounds.origin.x - shape.origin.x)
        .top(bounds.origin.y - shape.origin.y)
        .w(bounds.size.width)
        .h(bounds.size.height)
        .opacity(content_alpha(u, cx))
        .child(content);
    div()
        .id(id)
        .absolute()
        .left(shape.origin.x)
        .top(shape.origin.y)
        .w(shape.size.width)
        .h(shape.size.height)
        .rounded(radius)
        .bg(surface)
        .shadow(vec![lift])
        .opacity(surface_alpha(u, cx))
        .overflow_hidden()
        .child(content)
}

/// `panel` over the window, above everything in it.
pub(crate) fn over_window(panel: impl IntoElement, window: &Window) -> AnyElement {
    let viewport = window.viewport_size();
    let layer = div().relative().w(viewport.width).h(viewport.height).child(panel);
    deferred(anchored().position(point(screen_px(0.0), screen_px(0.0))).child(layer)).with_priority(2).into_any_element()
}

/// The surface over the window. `decorate` adds the key and pointer handlers of an open one.
pub(crate) fn overlay<T: 'static>(
    popout: &Popout,
    paint: Paint,
    window: &Window,
    cx: &mut Context<T>,
    outside: fn(&mut T, &MouseDownEvent, &mut Window, &mut Context<T>),
    decorate: impl FnOnce(Stateful<Div>, &mut Context<T>) -> Stateful<Div>,
) -> AnyElement {
    let Paint { id, u, bounds, content } = paint;
    let panel = grown(id, popout.anchor.get(), bounds, u, content, cx)
        .when(popout.open, |el| el.occlude().key_context(KEY_CONTEXT).on_mouse_down_out(cx.listener(outside)));
    over_window(decorate(panel, cx).focus_trap(id, &popout.focus), window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_stands_over_the_composer_only_when_there_is_little_room_above_it() {
        let viewport = size(screen_px(1200.0), screen_px(800.0));
        let (w, h) = (screen_px(320.0), screen_px(460.0));
        // Room above: it sits above, shortened to what is free.
        let above = place(screen_px(100.0), screen_px(552.0), viewport, w, h);
        assert_eq!(above.bottom(), screen_px(552.0));
        assert_eq!(above.size.height, screen_px(460.0));
        // A short window: it covers the composer instead of being a sliver.
        let over = place(screen_px(100.0), screen_px(192.0), size(screen_px(1200.0), screen_px(520.0)), w, h);
        assert!(over.bottom() > screen_px(192.0));
        assert_eq!(over.size.height, screen_px(460.0));
        assert!(over.top() >= screen_px(48.0));
        // Never past the right edge.
        let right = place(screen_px(1150.0), screen_px(552.0), viewport, w, h);
        assert_eq!(right.right(), screen_px(1192.0));
    }
}
