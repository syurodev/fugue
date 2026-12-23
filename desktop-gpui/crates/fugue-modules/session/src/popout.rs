//! A panel or menu that grows out of a chip and shrinks back into it (FUG-578): the card's mechanism (`card_shell.rs`:
//! the morph, the focus trap, the press outside, Escape) without a card's pills and rows. The owner draws the content at
//! its final size once; the growing surface uncovers it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, point, size, AnyElement, App, Bounds, BoxShadow, Context, Div, FocusHandle, MouseDownEvent, Pixels,
    ScrollHandle, Window,
};
use gpui_component::FocusTrapElement;

use ui_kit::{content_alpha, morph_bounds, px, screen_px, shape_at, surface_alpha, Morph, Tokens, CONTROL_H, RADIUS_CARD};

/// The key context of an open panel; Escape and the arrows are bound in it.
pub(crate) const KEY_CONTEXT: &str = "ComposerPanel";

/// How far the panel stays from the edges of the window, and from the composer it stands over.
const MARGIN: f32 = 8.0;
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

/// Where a panel of `width` and natural height `height` stands: above the composer, its left edge on the chip, or over
/// the composer when there is under `MIN_ROOM` free above.
pub(crate) fn place(
    chip: Bounds<Pixels>,
    composer: Bounds<Pixels>,
    viewport: gpui::Size<Pixels>,
    width: Pixels,
    height: Pixels,
) -> Bounds<Pixels> {
    let margin = px(MARGIN);
    let top = px(TOP_RESERVE);
    let left = chip.left().min(viewport.width - width - margin).max(margin);
    let above = composer.top() - margin;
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

/// The surface over the window. `decorate` adds the key and pointer handlers of an open one.
pub(crate) fn overlay<T: 'static>(
    popout: &Popout,
    paint: Paint,
    window: &Window,
    cx: &mut Context<T>,
    outside: fn(&mut T, &MouseDownEvent, &mut Window, &mut Context<T>),
    decorate: impl FnOnce(gpui::Stateful<Div>, &mut Context<T>) -> gpui::Stateful<Div>,
) -> AnyElement {
    let Paint { id, u, bounds, content } = paint;
    let anchor = popout.anchor.get();
    let shape_u = shape_at(u, cx);
    let shape = morph_bounds(anchor, bounds, shape_u);
    let t = Tokens::of(cx);
    let (surface, border, mut shade) = (t.surface_base, t.border_subtle, t.shadow);
    shade.a *= u;
    let lift = BoxShadow { color: shade, offset: point(px(0.0), px(12.0)), blur_radius: px(32.0), spread_radius: px(0.0), inset: false };
    let pill = px(CONTROL_H / 2.0);
    let eased = ui_kit::ease_in_out(shape_u);
    let radius = pill * (1.0 - eased) + px(RADIUS_CARD) * eased;
    // Laid out once at its final place; the surface uncovers it.
    let edge = screen_px(1.0);
    let content = div()
        .absolute()
        .left(bounds.origin.x - shape.origin.x - edge)
        .top(bounds.origin.y - shape.origin.y - edge)
        .w(bounds.size.width)
        .h(bounds.size.height)
        .opacity(content_alpha(u, cx))
        .child(content);
    let panel = div()
        .id(id)
        .absolute()
        .left(shape.origin.x)
        .top(shape.origin.y)
        .w(shape.size.width)
        .h(shape.size.height)
        .rounded(radius)
        .bg(surface)
        .border_1()
        .border_color(border)
        .shadow(vec![lift])
        .opacity(surface_alpha(u, cx))
        .overflow_hidden()
        .when(popout.open, |el| el.occlude().key_context(KEY_CONTEXT).on_mouse_down_out(cx.listener(outside)))
        .child(content);
    let panel = decorate(panel, cx).focus_trap(id, &popout.focus);
    let viewport = window.viewport_size();
    let layer = div().relative().w(viewport.width).h(viewport.height).child(panel);
    deferred(anchored().position(point(screen_px(0.0), screen_px(0.0))).child(layer)).with_priority(2).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(screen_px(x), screen_px(y)), size(screen_px(w), screen_px(h)))
    }

    #[test]
    fn a_panel_stands_over_the_composer_only_when_there_is_little_room_above_it() {
        let viewport = size(screen_px(1200.0), screen_px(800.0));
        let (w, h) = (screen_px(320.0), screen_px(460.0));
        // Room above: it sits above, shortened to what is free.
        let above = place(rect(100.0, 650.0, 120.0, 36.0), rect(80.0, 560.0, 780.0, 150.0), viewport, w, h);
        assert_eq!(above.bottom(), screen_px(552.0));
        assert_eq!(above.size.height, screen_px(460.0));
        // A short window: it covers the composer instead of being a sliver.
        let over = place(rect(100.0, 250.0, 120.0, 36.0), rect(80.0, 200.0, 780.0, 150.0), size(screen_px(1200.0), screen_px(520.0)), w, h);
        assert!(over.bottom() > screen_px(192.0));
        assert_eq!(over.size.height, screen_px(460.0));
        assert!(over.top() >= screen_px(48.0));
        // Never past the right edge.
        let right = place(rect(1150.0, 650.0, 40.0, 36.0), rect(80.0, 560.0, 1100.0, 150.0), viewport, w, h);
        assert_eq!(right.right(), screen_px(1192.0));
    }
}
