//! The element of a [`ColumnState`]: lays out what is near the screen, measures a little of the rest, and hears the
//! wheel and the pointer.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    point, relative, size, AnyElement, App, AvailableSpace, Bounds, ContentMask, DispatchPhase, Element, ElementId, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent,
    Style, Window,
};

use super::body::Body;
use super::{ColumnState, Inner, Unread};

/// Drawn beyond the screen on either side, so that a scroll shows no gap.
const OVERDRAW: f32 = 120.0;
/// The strip the scroll bar is in: a press there selects nothing.
const BAR: f32 = 16.0;

type Draw = Rc<dyn Fn(usize, &mut Window, &mut App) -> AnyElement>;
type Settled = Rc<dyn Fn(&mut App)>;

/// Fills its parent. `draw` makes one piece; `settled` is told, after the frame, when the place has changed.
pub fn measured_column(state: ColumnState, draw: Draw, settled: Settled) -> MeasuredColumn {
    MeasuredColumn { state, draw, settled }
}

pub struct MeasuredColumn {
    state: ColumnState,
    draw: Draw,
    settled: Settled,
}

/// The pieces laid out in one frame.
struct Laid<'a> {
    draw: &'a Draw,
    width: Pixels,
    pieces: Vec<(usize, AnyElement)>,
}

impl Laid<'_> {
    /// Lays piece `at` out, once a frame, and learns its height.
    fn lay(&mut self, inner: &mut Inner, at: usize, window: &mut Window, cx: &mut App) {
        if at >= inner.items.len() || self.pieces.iter().any(|(held, _)| *held == at) {
            return;
        }
        cx.default_global::<Unread>().0 = false;
        cx.default_global::<Body>().0 = None;
        let mut element = (self.draw)(at, window, cx);
        let space = size(AvailableSpace::Definite(self.width), AvailableSpace::MinContent);
        let height = element.layout_as_root(space, window, cx).height;
        let body = cx.default_global::<Body>().0.take().map(|id| {
            let bounds = window.layout_bounds(id);
            (bounds.origin.y - window.element_offset().y, bounds.size.height)
        });
        let (top, unread) = (inner.top, cx.default_global::<Unread>().0);
        let before = inner.items.get(at).and_then(|held| held.height);
        let was_stale = inner.items.get(at).is_some_and(|held| held.stale);
        if let Some(held) = inner.items.get_mut(at) {
            held.unread = unread;
            if !unread {
                (held.height, held.body, held.stale) = (Some(height), body, false);
            }
        }
        if let Some(before) = before.filter(|before| !unread && at == top && *before > Pixels::ZERO) {
            let now = inner.height(at);
            if was_stale && now != before {
                // Another width or text size: the same part stays above the view.
                inner.within *= now / before;
            } else if now < before && inner.within <= before {
                // A change at one place moves nothing above it.
                inner.within = inner.within.min(now);
            }
        }
        self.pieces.push((at, element));
    }
}

impl Element for MeasuredColumn {
    type RequestLayoutState = ();
    type PrepaintState = (Hitbox, Vec<AnyElement>);

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        (style.size.width, style.size.height) = (relative(1.0).into(), relative(1.0).into());
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> (Hitbox, Vec<AnyElement>) {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let inner = &mut *self.state.write();
        let (rem, width, view) = (window.rem_size(), bounds.size.width, bounds.size.height);
        // While a slot is dragged or grows, only what is drawn is measured.
        let resized = inner.width != width || inner.rem != rem;
        if resized {
            inner.items.iter_mut().for_each(|held| (held.stale, held.unread) = (true, false));
            (inner.width, inner.rem) = (width, rem);
        }
        inner.view = bounds;
        let count = inner.items.len();
        if count == 0 {
            inner.drawn.clear();
            return (hitbox, Vec::new());
        }
        let mut laid = Laid { draw: &self.draw, width, pieces: Vec::new() };

        if let Some((at, part)) = inner.aim {
            let at = at.min(count - 1);
            (inner.top, inner.within) = (at, Pixels::ZERO);
            laid.lay(inner, at, window, cx);
            // The top of a piece is the top of all of it, with what stands above its body.
            let (above, body) = inner.body(at);
            inner.within = if part > 0.0 { above + body * part } else { Pixels::ZERO };
            if inner.items.get(at).is_some_and(|held| held.height.is_some() && !held.unread) {
                inner.aim = None;
            }
        }
        inner.top = inner.top.min(count - 1);
        // Still where a jump left it: what layout moves it by from here is not a scroll by the person.
        let stood = inner.landed == Some((inner.top, inner.within));
        laid.lay(inner, inner.top, window, cx);
        while inner.within < Pixels::ZERO && inner.top > 0 {
            inner.top -= 1;
            laid.lay(inner, inner.top, window, cx);
            inner.within += inner.height(inner.top);
        }
        inner.within = inner.within.max(Pixels::ZERO);
        while inner.aim.is_none() && inner.top + 1 < count && inner.within >= inner.height(inner.top) {
            inner.within -= inner.height(inner.top);
            inner.top += 1;
            laid.lay(inner, inner.top, window, cx);
        }
        let over = crate::screen_px(OVERDRAW);
        let (mut end, mut bottom) = (inner.top + 1, inner.height(inner.top) - inner.within);
        while end < count && bottom < view + over {
            laid.lay(inner, end, window, cx);
            bottom += inner.height(end);
            end += 1;
        }
        // The column never ends above the foot of the view while there is more of it above.
        if end == count && bottom < view {
            inner.within -= view - bottom;
            while inner.within < Pixels::ZERO && inner.top > 0 {
                inner.top -= 1;
                laid.lay(inner, inner.top, window, cx);
                inner.within += inner.height(inner.top);
            }
            inner.within = inner.within.max(Pixels::ZERO);
        }
        let (mut first, mut above) = (inner.top, inner.within);
        while first > 0 && above < over {
            first -= 1;
            laid.lay(inner, first, window, cx);
            above += inner.height(first);
        }
        if let Some((from, to)) = inner.held {
            for at in from..=to {
                laid.lay(inner, at, window, cx);
            }
        }

        if inner.landing && inner.aim.is_none() {
            (inner.landing, inner.landed) = (false, Some((inner.top, inner.within)));
        } else if stood {
            inner.landed = Some((inner.top, inner.within));
        }

        // In document order: it is the order a selection over them is copied in.
        laid.pieces.sort_unstable_by_key(|piece| piece.0);
        // Where each laid piece starts, summed once: a selection can hold many.
        let origin = bounds.top() - inner.within - inner.above(inner.top);
        let mut summed = (0, origin);
        let tops: Vec<Pixels> = laid
            .pieces
            .iter()
            .map(|(at, _)| {
                summed = (*at, (summed.0..*at).fold(summed.1, |sum, between| sum + inner.height(between)));
                summed.1
            })
            .collect();
        // Pieces only walked past on the way are measured and not painted.
        let (from, to) = (bounds.top() - over, bounds.bottom() + over);
        let mut kept: Vec<(Pixels, (usize, AnyElement))> = tops.into_iter().zip(laid.pieces.drain(..)).collect();
        kept.retain(|(top, (at, _))| {
            *top < to && *top + inner.height(*at) > from || inner.held.is_some_and(|(first, last)| (first..=last).contains(at))
        });
        inner.drawn = kept.iter().map(|(top, (at, _))| (*at, *top, inner.height(*at))).collect();
        let painted: Vec<usize> = kept.iter().map(|(_, (at, _))| *at).collect();
        let mut pieces = Vec::with_capacity(kept.len());
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (top, (_, mut element)) in kept {
                element.prepaint_at(point(bounds.left(), top), window, cx);
                pieces.push(element);
            }
        });

        // A little more of the rest, nearest first. These are laid out and not painted.
        if !resized && inner.pending() > 0 {
            let started = Instant::now();
            let mut measured = Laid { draw: &self.draw, width, pieces: Vec::new() };
            let top = inner.top;
            let nearest = (1..count).flat_map(|far| [top.checked_add(far), top.checked_sub(far)]).flatten();
            for at in nearest.filter(|at| *at < count) {
                let wanted = inner.items.get(at).is_some_and(|held| (held.height.is_none() || held.stale) && !held.unread);
                if wanted && !painted.contains(&at) {
                    measured.lay(inner, at, window, cx);
                    if started.elapsed() >= inner.budget {
                        break;
                    }
                }
            }
        }
        // A piece not read tells of itself once it is: it asks for no frames.
        let more = inner
            .items
            .iter()
            .enumerate()
            .any(|(at, held)| (held.height.is_none() || held.stale) && !held.unread && !painted.contains(&at));
        if more || resized {
            window.request_animation_frame();
        }
        let settled = self.settled.clone();
        cx.defer(move |cx| settled(cx));
        (hitbox, pieces)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut (Hitbox, Vec<AnyElement>),
        window: &mut Window,
        cx: &mut App,
    ) {
        let view = window.current_view();
        let hitbox = prepaint.0.id;
        // Registered before the pieces paint, so that a sideways scroller inside one hears the wheel first.
        let state = self.state.clone();
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                let by = event.delta.pixel_delta(window.line_height()).y;
                if by != Pixels::ZERO {
                    state.scroll_by(-by);
                    cx.notify(view);
                }
            }
        });
        let state = self.state.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
            // A press anywhere else drops the selection, and its pieces need not be drawn any more.
            if phase == DispatchPhase::Capture && !bounds.contains(&event.position) {
                let mut inner = state.write();
                (inner.press, inner.held, inner.dragging) = (None, None, false);
            }
            let words = bounds.contains(&event.position) && event.position.x < bounds.right() - crate::screen_px(BAR);
            if phase == DispatchPhase::Capture && event.button == MouseButton::Left && words {
                let mut inner = state.write();
                let Some(at) = inner.piece_under(event.position.y) else { return };
                if !(event.modifiers.shift && inner.press.is_some()) {
                    (inner.press, inner.held) = (Some(at), None);
                }
                let press = inner.press.unwrap_or(at);
                inner.hold_to(press);
                inner.hold_to(at);
                inner.dragging = true;
            }
        });
        let state = self.state.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.pressed_button == Some(MouseButton::Left) && state.read().dragging {
                let mut inner = state.write();
                if let Some(at) = inner.piece_under(event.position.y) {
                    let held = inner.held;
                    inner.hold_to(at);
                    if held != inner.held {
                        cx.notify(view);
                    }
                }
            }
        });
        let state = self.state.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
            if phase == DispatchPhase::Capture {
                state.write().dragging = false;
            }
        });
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for piece in &mut prepaint.1 {
                piece.paint(window, cx);
            }
        });
    }
}
