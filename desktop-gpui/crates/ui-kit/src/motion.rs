//! Fugue's hand-built motion (FUG-571). Only `ui-kit` may build an animation (`internal/arch` enforces it for
//! the whole crate) and its helpers live here and in `morph.rs`; the Kit's own components animate by themselves and are not wrapped.
//!
//! Every helper here goes through GPUI's animation element, which draws the final state and schedules no
//! frames while `App::reduce_motion` is set. A new helper keeps to that. What the agent can set moving is also left
//! still in a window that is not in front: it asks [`motion_off`]. The marks that say the agent is at work, shimmers and
//! the activity dots, are not: they go on there, slower. How long Fugue's own morphs and tweens take is in `timing.rs`.

use crate::code_jump::{MARK_GOES, MARK_STAYS};
use std::f32::consts::PI;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{div, Animation, AnimationExt as _, AnyElement, App, Context, Div, ElementId, FocusHandle, Hsla, Pixels, Stateful, Window};

use crate::px;
use crate::timing::{Follow, FRAME_BEHIND};

/// Whether this window draws without motion: motion is reduced, or the window is not the one in front, where nobody
/// watches it move. A window is drawn again when that changes.
pub fn motion_off(window: &Window, cx: &App) -> bool {
    cx.reduce_motion() || !window.is_window_active()
}

/// Draws `element` once through `length`, with `opacity(t)` (`t` runs 0 to 1, linearly) as its opacity. The
/// animation is kept per `id`: the same id with the same length continues, it does not start again.
pub fn fade_in(element: Div, id: impl Into<ElementId>, length: Duration, opacity: impl Fn(f32) -> f32 + 'static) -> AnyElement {
    element.with_animation(id, Animation::new(length), move |el, t| el.opacity(opacity(t))).into_any_element()
}

/// A tint that stands for a moment over what a jump went to, then goes. Under reduced motion it stands as long and
/// goes without fading.
pub fn flash(id: impl Into<ElementId>, element: Div, window: &mut Window, cx: &mut App) -> AnyElement {
    let id = id.into();
    if cx.reduce_motion() {
        let shown = still_tint(id, window, cx);
        return element.opacity(if shown { 1.0 } else { 0.0 }).into_any_element();
    }
    let (stays, goes) = (MARK_STAYS.as_secs_f32(), MARK_GOES.as_secs_f32());
    let (length, held) = (MARK_STAYS + MARK_GOES, stays / (stays + goes));
    element
        .with_animation(id, Animation::new(length), move |el, t| {
            let shown = match t {
                t if t >= 1.0 => 0.0,
                t if t <= held => 1.0,
                t => 1.0 - (t - held) / (1.0 - held),
            };
            el.opacity(shown)
        })
        .into_any_element()
}

/// Whether a tint that stands still is to be drawn. GPUI draws a one-shot animation at its end under reduced motion,
/// so a timer takes the tint off.
fn still_tint(id: ElementId, window: &mut Window, cx: &mut App) -> bool {
    let over = window.use_keyed_state(id, cx, |_, cx| {
        cx.spawn(async move |over, cx| {
            cx.background_executor().timer(MARK_STAYS + MARK_GOES).await;
            over.update(cx, |over: &mut bool, cx| {
                *over = true;
                cx.notify();
            })
            .ok();
        })
        .detach();
        false
    });
    !*over.read(cx)
}

/// How long [`change_height`] takes.
pub const HEIGHT_TIME: Duration = Follow::RESIZE.length;

/// `element` growing or shrinking from one height to another, once per `id`. What does not fit yet is clipped. The
/// caller does not use it under reduced motion.
pub fn change_height(element: Stateful<Div>, id: impl Into<ElementId>, from: Pixels, to: Pixels) -> AnyElement {
    let grown = Animation::new(HEIGHT_TIME).with_easing(Follow::RESIZE.ease);
    element.overflow_hidden().with_animation(id, grown, move |element, at| element.h(from + (to - from) * at)).into_any_element()
}

/// `element` filled with `fill`, rising there once from `share` of its strength: a surface that was drawn quieter
/// settles into its normal one. The caller does not use it under reduced motion.
pub fn settle_fill(element: Div, id: impl Into<ElementId>, fill: Hsla, share: f32, length: Duration) -> AnyElement {
    let filled = move |el: Div, t: f32| el.bg(fill.opacity(share + (1.0 - share) * t));
    element.with_animation(id, Animation::new(length), filled).into_any_element()
}

const ACTIVITY_DOT: f32 = 4.0;
const ACTIVITY_GAP: f32 = 3.0;
const ACTIVITY_LIFT: f32 = 3.0;
/// One round of the three hops. A loop, not a transition, so it has no role in `timing.rs`.
const ACTIVITY_PERIOD: Duration = Duration::from_millis(1200);
/// The frames of one round: 20 a second. A hop lifts 3 px in 480 ms, at most 19.6 px/s, so at this rate no frame moves
/// a dot more than one of them.
const ACTIVITY_STEPS: usize = 24;
/// In a window that is not in front a round takes twice as long and steps as often as such a window is drawn.
const ACTIVITY_BEHIND_PERIOD: Duration = Duration::from_millis(2400);
const ACTIVITY_BEHIND_STEPS: usize = (ACTIVITY_BEHIND_PERIOD.as_millis() / FRAME_BEHIND.as_millis()) as usize;
/// The share of a round between one dot's hop and the next, and the share a hop lasts.
const ACTIVITY_STAGGER: f32 = 0.15;
const ACTIVITY_AIR: f32 = 0.4;

/// How high dot `ix` is, 0 to 1, at `t` of a round. Every dot is down at `t` 0, the frame reduced motion holds.
fn hop(t: f32, ix: usize) -> f32 {
    let at = (t - ix as f32 * ACTIVITY_STAGGER).rem_euclid(1.0);
    if at < ACTIVITY_AIR {
        (PI * at / ACTIVITY_AIR).sin()
    } else {
        0.0
    }
}

/// The width of the mark of activity.
pub const ACTIVITY_W: f32 = 3.0 * ACTIVITY_DOT + 2.0 * ACTIVITY_GAP;

/// Three dots that hop in turn, the mark of something at work, slower in a window that is not in front. With `moving`
/// off they stand still and no animation is built, so it asks for no frames. The room taken is the same either way.
///
/// Every mark steps on the same instants of the app's clock, so several on screen share their frames. A cap on the rate
/// (`with_max_fps`) does not align them, and under Xvfb a cap of 20 drew 16 a second, as each wait starts at a frame
/// and ends at a later one.
pub fn activity_dots(id: impl Into<ElementId>, color: Hsla, moving: bool) -> AnyElement {
    ActivityDots { id: id.into(), color, moving }.into_any_element()
}

#[derive(IntoElement)]
struct ActivityDots {
    id: ElementId,
    color: Hsla,
    moving: bool,
}

impl RenderOnce for ActivityDots {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let color = self.color;
        let room = div().relative().flex_shrink_0().w(px(ACTIVITY_W)).h(px(ACTIVITY_DOT + 2.0 * ACTIVITY_LIFT));
        let draw = move |room: Div, t: f32| {
            room.children((0..3).map(|ix| {
                div()
                    .absolute()
                    .left(px(ix as f32 * (ACTIVITY_DOT + ACTIVITY_GAP)))
                    .bottom(px(ACTIVITY_LIFT * (1.0 + hop(t, ix))))
                    .size(px(ACTIVITY_DOT))
                    .rounded_full()
                    .bg(color)
            }))
        };
        if self.moving {
            let (period, steps) = match window.is_window_active() {
                true => (ACTIVITY_PERIOD, ACTIVITY_STEPS),
                false => (ACTIVITY_BEHIND_PERIOD, ACTIVITY_BEHIND_STEPS),
            };
            let animation = Animation::new(period).repeat_synced().with_steps(steps);
            room.with_animation(self.id, animation, draw).into_any_element()
        } else {
            draw(room, 0.0).into_any_element()
        }
    }
}

/// Runs `then` once, after the frame being built is laid out: for what needs a size gpui knows only then. It runs only
/// if `focus` is still held in an active window by then. `then` gets no window, so it cannot ask for another frame:
/// nothing moves, and reduced motion has nothing to stop.
pub fn after_layout<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    focus: &FocusHandle,
    then: impl FnOnce(&mut V, &mut Context<V>) + 'static,
) {
    let focus = focus.clone();
    cx.on_next_frame(window, move |this, window, cx| {
        if window.is_window_active() && focus.is_focused(window) {
            then(this, cx);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dot_rests_at_the_still_frame_and_each_hops_in_turn() {
        for ix in 0..3 {
            assert!(hop(0.0, ix).abs() < 1e-6, "dot {ix} is up at rest");
            let peak = ix as f32 * ACTIVITY_STAGGER + ACTIVITY_AIR / 2.0;
            assert!((hop(peak, ix) - 1.0).abs() < 1e-6, "dot {ix} has no hop");
        }
    }

    struct Working(std::rc::Rc<std::cell::Cell<usize>>);

    impl gpui::Render for Working {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            activity_dots("dots", gpui::black(), true)
        }
    }

    #[gpui::test]
    fn the_mark_of_activity_goes_on_behind_slower_and_drawn_less_often(cx: &mut gpui::TestAppContext) {
        let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
        let held = drawn.clone();
        let (_, cx) = cx.add_window_view(|_, _| Working(held));
        // How often the dots are drawn again over two hops in front, with nothing else changing.
        let redraws = |cx: &mut gpui::VisualTestContext| {
            let before = drawn.get();
            for _ in 0..2 * ACTIVITY_STEPS {
                cx.executor().advance_clock(ACTIVITY_PERIOD / ACTIVITY_STEPS as u32);
                cx.run_until_parked();
            }
            drawn.get() - before
        };
        // The test platform opens a window behind, where nothing moves.
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        let front = redraws(cx);
        assert!(front > ACTIVITY_STEPS, "the dots are drawn {front} times in front");
        cx.deactivate_window();
        // Ten a second: twenty-four steps of a hop that takes twice as long.
        let behind = redraws(cx);
        assert!((22..=25).contains(&behind), "the dots are drawn {behind} times behind");
    }

    struct Tinted(std::rc::Rc<std::cell::Cell<bool>>);

    impl gpui::Render for Tinted {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.set(still_tint("tint".into(), window, cx));
            div()
        }
    }

    #[gpui::test]
    fn a_tint_that_stands_still_is_taken_off_in_time(cx: &mut gpui::TestAppContext) {
        let shown = std::rc::Rc::new(std::cell::Cell::new(false));
        let held = shown.clone();
        let (_, cx) = cx.add_window_view(|_, _| Tinted(held));
        cx.run_until_parked();
        assert!(shown.get());
        cx.executor().advance_clock(MARK_STAYS + MARK_GOES);
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(!shown.get());
    }
}
