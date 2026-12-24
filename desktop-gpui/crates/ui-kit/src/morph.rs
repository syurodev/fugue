//! A surface that grows out of a smaller one and back, such as a pill that becomes a card (FUG-590). One linear
//! progress drives it: geometry is eased from it, fades are timed on it. Nothing here overshoots, because a surface
//! that passes its size and comes back is read as bobbing.

use std::cell::Cell;
use std::time::Duration;

use gpui::{point, size, App, Bounds, Pixels, Point, Window};
use gpui_base::motion::{Easing, ReducedMotion, Transition, TransitionState};

use crate::px;

/// How long a card takes to open and to close.
const OPEN_FOR: Duration = Duration::from_millis(460);
const CLOSE_FOR: Duration = Duration::from_millis(380);
/// How long a surface that only fades under reduced motion takes to do it.
const REDUCED_FADE: Duration = Duration::from_millis(120);
/// When the first shared element leaves, and how long after it each next one does, as shares of the progress.
const FLIGHT_START: f32 = 0.14;
const FLIGHT_STAGGER: f32 = 0.04;
/// How far a flight bends towards the corner under its destination (0 is a straight line), and the extra sag in
/// design pixels.
const ARC_BEND: f32 = 0.75;
const ARC_SAG: f32 = 16.0;

/// The progress of one morph. The owner keeps it and samples it on every render, closed or open. The first opening starts
/// from 0 even when the first sample already asks for it.
pub struct Morph {
    state: TransitionState<f32>,
    primed: Cell<bool>,
    open_for: Duration,
    close_for: Duration,
    /// Under reduced motion it still runs, for a short fade, and the owner holds the shape still (`shape_at`).
    fades: bool,
}

/// The card's morph, which jumps to its end under reduced motion.
impl Default for Morph {
    fn default() -> Self {
        Self { state: TransitionState::default(), primed: Cell::new(true), open_for: OPEN_FOR, close_for: CLOSE_FOR, fades: false }
    }
}

impl Morph {
    /// A morph with its own durations, that fades briefly under reduced motion instead of jumping.
    pub fn lasting(open_ms: u64, close_ms: u64) -> Self {
        let (open_for, close_for) = (Duration::from_millis(open_ms), Duration::from_millis(close_ms));
        Self { state: TransitionState::default(), primed: Cell::new(false), open_for, close_for, fades: true }
    }

    /// One like `lasting` that already stands where its first sample asks.
    pub(crate) fn settled(open_ms: u64, close_ms: u64) -> Self {
        Self { primed: Cell::new(true), ..Self::lasting(open_ms, close_ms) }
    }

    /// The linear progress towards `open`, 0 closed and 1 open. Frames are requested only while it moves. Turning
    /// round half-way goes on from the current value, and reduced motion jumps to the end (or fades, see `lasting`).
    pub fn progress(&self, open: bool, window: &mut Window, cx: &mut App) -> f32 {
        let length = if open { self.open_for } else { self.close_for };
        let mut policy = Transition::new(length).easing(Easing::Linear);
        if self.fades && cx.reduce_motion() {
            policy = Transition::new(REDUCED_FADE).easing(Easing::Linear).reduced_motion(ReducedMotion::Continue);
        }
        if !self.primed.replace(true) {
            self.state.sample(0.0, policy.clone(), window, cx);
        }
        self.state.sample(if open { 1.0 } else { 0.0 }, policy, window, cx).value
    }
}

/// Cubic ease-in-out: a slow start, a fast middle and a long landing that never passes 1.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Cubic ease-out: fast from the first frame, a long landing that never passes 1.
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// 0 up to `from`, 1 from `to` on, smooth in between: the timing of one fade.
pub fn ramp(u: f32, from: f32, to: f32) -> f32 {
    let x = ((u - from) / (to - from)).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The outline of the surface at progress `u`. Width and height are even whole pixels and the centre is a whole
/// pixel, so the edges cannot wobble while it grows.
pub fn morph_bounds(from: Bounds<Pixels>, to: Bounds<Pixels>, u: f32) -> Bounds<Pixels> {
    if u >= 1.0 {
        return to;
    }
    if u <= 0.0 {
        return from;
    }
    let t = ease_in_out(u);
    let mix = |a: Pixels, b: Pixels| lerp(a.as_f32(), b.as_f32(), t);
    let even = |v: f32| (v / 2.0).round() * 2.0;
    let width = even(mix(from.size.width, to.size.width));
    let height = even(mix(from.size.height, to.size.height));
    let centre_x = mix(from.center().x, to.center().x).round();
    let centre_y = mix(from.center().y, to.center().y).round();
    Bounds::new(point(gpui::px(centre_x - width / 2.0), gpui::px(centre_y - height / 2.0)), size(gpui::px(width), gpui::px(height)))
}

/// A shared element's flight from its place on the small surface to its place on the large one, along a parabola.
/// Element `index` leaves a little after the one before it, and all land together at the end.
#[derive(Clone, Copy, Debug)]
pub struct Flight {
    /// The element's own eased progress, to size it by.
    pub t: f32,
}

impl Flight {
    pub fn at(u: f32, index: usize) -> Self {
        let start = FLIGHT_START + FLIGHT_STAGGER * index as f32;
        Self { t: ease_in_out((u - start) / (1.0 - start)) }
    }

    /// The element's centre between `from` and `to`. The control point leans towards the corner under the
    /// destination, so an element leaves sideways and arrives climbing into its place.
    pub fn point(&self, from: Point<Pixels>, to: Point<Pixels>) -> Point<Pixels> {
        let axis = |a: f32, c: f32, b: f32| gpui::px(lerp(lerp(a, c, self.t), lerp(c, b, self.t), self.t));
        let (ax, ay, bx, by) = (from.x.as_f32(), from.y.as_f32(), to.x.as_f32(), to.y.as_f32());
        let control_x = lerp((ax + bx) / 2.0, bx, ARC_BEND);
        let control_y = lerp((ay + by) / 2.0, ay, ARC_BEND) + px(ARC_SAG).as_f32();
        point(axis(ax, control_x, bx), axis(ay, control_y, by))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(gpui::px(x), gpui::px(y)), size(gpui::px(w), gpui::px(h)))
    }

    #[test]
    fn easing_never_passes_its_ends() {
        let mut last = 0.0;
        for step in 0..=100 {
            let value = ease_in_out(step as f32 / 100.0);
            assert!((0.0..=1.0).contains(&value) && value >= last);
            last = value;
        }
    }

    #[test]
    fn the_surface_starts_and_ends_on_its_outlines_with_even_sizes_between() {
        let (from, to) = (rect(10.0, 500.0, 141.0, 31.0), rect(10.0, 200.0, 320.0, 331.0));
        assert_eq!(morph_bounds(from, to, 0.0), from);
        assert_eq!(morph_bounds(from, to, 1.0), to);
        let mid = morph_bounds(from, to, 0.37);
        assert_eq!(mid.size.width.as_f32() % 2.0, 0.0);
        assert_eq!(mid.size.height.as_f32() % 2.0, 0.0);
    }

    #[test]
    fn flights_start_in_turn_and_land_together() {
        let (from, to) = (point(gpui::px(0.0), gpui::px(100.0)), point(gpui::px(40.0), gpui::px(0.0)));
        assert_eq!(Flight::at(0.16, 1).t, 0.0);
        assert!(Flight::at(0.16, 0).t > 0.0);
        for index in 0..4 {
            assert_eq!(Flight::at(1.0, index).point(from, to), to);
            assert_eq!(Flight::at(0.0, index).point(from, to), from);
        }
    }
}
