//! A slot that changes module (FUG-638): what was there fades out, what arrives waits, then fades in while it travels
//! a little along the rail's direction. And the wash behind the rail's active item, which slides to the next one.
//!
//! Both are timed by the executor's clock, ask for frames only while they move, and hold no content: the owner draws
//! the two layers at the opacity and offset given here.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, App, ElementId, Hsla, Pixels, Window};
use gpui_component::ActiveTheme as _;

use crate::morph::ease_in_out;
use crate::px;
use crate::timing::{Follow, ModuleSwitch, REDUCED_FADE};

/// How far what arrives travels, in design pixels.
const TRAVEL: f32 = 8.0;

/// What is drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwapAt {
    /// The opacity of what leaves.
    pub leaving: f32,
    /// The opacity of what arrives.
    pub arriving: f32,
    /// How far below its place what arrives is drawn; above it when negative.
    pub shift: Pixels,
}

/// Which picture goes on leaving after a second switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaves {
    /// The one that was leaving already.
    Earlier,
    /// The one that was arriving.
    Newer,
    Nothing,
}

/// One switch on its way.
#[derive(Clone, Copy, Debug)]
pub struct Swap {
    since: Instant,
    /// The opacity each layer starts from. What arrives at 0 waits for what leaves first.
    leaving: f32,
    arriving: f32,
    /// 1 when what arrives comes up from below, -1 when it comes down from above, 0 when it does not travel.
    from: f32,
}

/// A switch as it stands some time in: the two opacities, the share of the travel still to go and whether it is over.
struct Sample {
    leaving: f32,
    arriving: f32,
    way: f32,
}

impl Swap {
    /// A switch from a slot at rest. `below` when the new module's rail item stands under the old one's.
    pub fn new(now: Instant, below: bool) -> Self {
        Self { since: now, leaving: 1.0, arriving: 0.0, from: if below { 1.0 } else { -1.0 } }
    }

    fn arrive(reduced: bool) -> Duration {
        if reduced {
            REDUCED_FADE
        } else {
            ModuleSwitch::ROLE.arrive
        }
    }

    fn sample(&self, elapsed: Duration, reduced: bool, ease: impl Fn(f32) -> f32) -> Sample {
        let role = ModuleSwitch::ROLE;
        let over = |time: Duration, span: Duration| time.as_secs_f32() / span.as_secs_f32();
        let leaving = (self.leaving - over(elapsed, role.leave)).max(0.0);
        let arrive = Self::arrive(reduced);
        let part =
            if self.arriving > 0.0 { self.arriving + over(elapsed, arrive) } else { over(elapsed.saturating_sub(role.wait), arrive) };
        let part = part.min(1.0);
        // One that turns back half way is where it stands: it only comes up to full strength.
        let way = if reduced || self.arriving > 0.0 { 0.0 } else { 1.0 - ease(part) };
        Sample { leaving, arriving: part, way }
    }

    /// How long this switch takes from its press.
    pub fn length(&self, reduced: bool) -> Duration {
        let role = ModuleSwitch::ROLE;
        let arrive = Self::arrive(reduced);
        let rise = if self.arriving > 0.0 { arrive.mul_f32(1.0 - self.arriving) } else { role.wait + arrive };
        rise.max(role.leave.mul_f32(self.leaving))
    }

    /// The switch that follows this one at `now`, from what is drawn then. `back` when it returns to what is leaving,
    /// which then comes up again from where it stands; `below` as in `new`, for the module now asked for.
    pub fn onto(&self, now: Instant, back: bool, below: bool, reduced: bool) -> (Self, Leaves) {
        let at = self.sample(now.saturating_duration_since(self.since), reduced, |u| u);
        let fresh = Self::new(now, below);
        if back && at.leaving > 0.0 {
            let leaves = if at.arriving > 0.0 { Leaves::Newer } else { Leaves::Nothing };
            return (Self { leaving: at.arriving, arriving: at.leaving, ..fresh }, leaves);
        }
        // Only one picture leaves: the stronger of the two on screen.
        if at.arriving > 0.0 && at.arriving >= at.leaving {
            (Self { leaving: at.arriving, ..fresh }, Leaves::Newer)
        } else {
            (Self { leaving: at.leaving, ..fresh }, Leaves::Earlier)
        }
    }

    /// The frame to draw, asking for the next one; `None` once both layers have arrived.
    pub fn at(&self, window: &mut Window, cx: &App) -> Option<SwapAt> {
        let elapsed = cx.background_executor().now().saturating_duration_since(self.since);
        let reduced = cx.reduce_motion();
        if elapsed >= self.length(reduced) {
            return None;
        }
        window.request_animation_frame();
        let curve = &cx.theme().motion_tokens().easing_enter;
        let sample = self.sample(elapsed, reduced, |u| curve.sample(u));
        Some(SwapAt { leaving: sample.leaving, arriving: sample.arriving, shift: px(TRAVEL * self.from * sample.way) })
    }
}

/// Where the wash is drawn, and the change it is in the middle of.
#[derive(Clone, Copy, Default)]
struct Wash {
    target: Option<f32>,
    from: (f32, f32),
    shown: (f32, f32),
    since: Option<Instant>,
}

impl Wash {
    /// The wash's offset and opacity at `now` on its way to `target`, and whether it is still moving. `slide` says how
    /// a new target is taken: on its way there, or at once.
    fn step(&mut self, target: Option<f32>, slide: bool, now: Instant) -> ((f32, f32), bool) {
        if target != self.target {
            // One that was not to be seen appears where it is asked for.
            if let (Some(y), true) = (target, self.shown.1 == 0.0) {
                self.shown.0 = y;
            }
            self.target = target;
            self.from = self.shown;
            self.since = slide.then_some(now);
        }
        let end = (target.unwrap_or(self.shown.0), if target.is_some() { 1.0 } else { 0.0 });
        let part = self.since.map_or(1.0, |since| now.saturating_duration_since(since).as_secs_f32() / Follow::BADGE.length.as_secs_f32());
        if part >= 1.0 {
            self.since = None;
            self.shown = end;
            return (end, false);
        }
        let t = ease_in_out(part);
        self.shown = (self.from.0 + (end.0 - self.from.0) * t, self.from.1 + (end.1 - self.from.1) * t);
        (self.shown, true)
    }
}

/// The wash behind the active item of a column: a square of `side`, `at` pixels below the column's top.
#[derive(IntoElement)]
pub struct SlidingWash {
    id: ElementId,
    at: Option<f32>,
    slide: bool,
    side: Pixels,
    radius: Pixels,
    color: Hsla,
}

/// The wash at `at` (none when no item is the active one). With `slide` a new place is travelled to; reduced motion
/// takes it at once.
pub fn sliding_wash(
    id: impl Into<ElementId>,
    at: Option<Pixels>,
    slide: bool,
    (side, radius): (Pixels, Pixels),
    color: Hsla,
) -> SlidingWash {
    SlidingWash { id: id.into(), at: at.map(f32::from), slide, side, radius, color }
}

impl RenderOnce for SlidingWash {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let wash = window.use_keyed_state(self.id, cx, |_, _| Wash::default());
        let (target, slide, now) = (self.at, self.slide && !cx.reduce_motion(), cx.background_executor().now());
        let ((top, alpha), moving) = wash.update(cx, |wash, _| wash.step(target, slide, now));
        if moving {
            window.request_animation_frame();
        }
        let square = div().absolute().left_0().top(crate::screen_px(top)).size(self.side).rounded(self.radius).bg(self.color);
        square.opacity(alpha)
    }
}

#[cfg(test)]
#[path = "module_switch_tests.rs"]
mod tests;
