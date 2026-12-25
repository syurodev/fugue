//! The small changes of state (FUG-637): a chevron that turns, what a press opened fading in, a status dot changing
//! colour, a badge coming and going, and one icon of a button giving way to another. None of them loops, and each asks
//! for frames only while it moves.
//!
//! A row of a virtual list loses its element state when it scrolls away, so what the user's press plays is drawn from
//! the time since that press, which the list's owner keeps by the row's key (`Press`). The keyboard stays instant.

use std::f32::consts::FRAC_PI_2;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, radians, AnyElement, App, Div, ElementId, Hsla, Rgba, Window};
use gpui_component::Icon;
use gpui_kit_assets::IconName as Lucide;

use crate::appear::{fade_alpha, fade_time};
use crate::morph::ease_in_out;
use crate::px;
use crate::reveal::Tween;
use crate::rows::status_dot;
use crate::timing::Follow;
use crate::widgets::{lucide, ICON_SM};

/// When something that opens was last pressed, and how long after the press before it.
pub type Press = (Instant, Option<Duration>);

/// A press that follows `previous` at `now`.
pub(crate) fn next_press(previous: Option<Press>, now: Instant) -> Press {
    (now, previous.map(|(at, _)| now.saturating_duration_since(at)))
}

/// Whether a motion that a press would play is left out: reduced motion, or the keyboard worked the thing.
fn still(window: &Window, cx: &App) -> bool {
    cx.reduce_motion() || window.last_input_was_keyboard()
}

/// How open a chevron is drawn, 0 closed to 1 open, on its way to `open` over `span`. A second press before the first
/// turn ended goes on from the angle drawn then.
fn openness(open: bool, press: Option<Press>, now: Instant, span: Duration) -> f32 {
    let target = if open { 1.0 } else { 0.0 };
    let Some((at, before)) = press else { return target };
    let lead = before.map_or(Duration::ZERO, |before| span.saturating_sub(before));
    let run = now.saturating_duration_since(at) + lead;
    if run >= span {
        return target;
    }
    let part = ease_in_out(run.as_secs_f32() / span.as_secs_f32());
    if open {
        part
    } else {
        1.0 - part
    }
}

/// The chevron of something that opens: right while closed, down while open, turning between them after a press.
#[derive(IntoElement)]
pub struct Chevron {
    open: bool,
    press: Option<Press>,
    size: f32,
}

impl Chevron {
    pub fn new(open: bool, press: Option<Press>, size: f32) -> Self {
        Self { open, press, size }
    }
}

impl RenderOnce for Chevron {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = if self.open { 1.0 } else { 0.0 };
        let u = if still(window, cx) { target } else { openness(self.open, self.press, Instant::now(), Follow::STATE.length) };
        if u != target {
            window.request_animation_frame();
        }
        // At rest each end is its own glyph, so a still chevron is drawn exactly as it always was.
        if u >= 1.0 {
            lucide(Lucide::ChevronDown, self.size, cx)
        } else if u <= 0.0 {
            lucide(Lucide::ChevronRight, self.size, cx)
        } else {
            lucide(Lucide::ChevronRight, self.size, cx).rotate(radians(u * FRAC_PI_2))
        }
    }
}

/// `icon_slot` for a line that opens.
pub fn chevron_slot(open: bool, press: Option<Press>) -> Div {
    div().flex_shrink_0().size(px(ICON_SM)).flex().items_center().justify_center().child(Chevron::new(open, press, ICON_SM))
}

/// What a press opened.
#[derive(IntoElement)]
pub struct Unfold {
    content: AnyElement,
    press: Option<Press>,
}

/// `content`, fading in if `press` opened it a moment ago. It takes its full room from the first frame, and whatever
/// arrives in it later does not start the fade again.
pub fn unfold(content: impl IntoElement, press: Option<Press>) -> Unfold {
    Unfold { content: content.into_any_element(), press }
}

/// How opaque what `press` opened is at `now`. Below 1 it is still coming in.
fn unfold_alpha(press: Option<Press>, now: Instant, rise: Duration) -> f32 {
    press.map_or(1.0, |(at, _)| fade_alpha(now.saturating_duration_since(at), Duration::ZERO, rise))
}

impl RenderOnce for Unfold {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let alpha = if still(window, cx) { 1.0 } else { unfold_alpha(self.press, Instant::now(), fade_time(cx)) };
        if alpha < 1.0 {
            window.request_animation_frame();
        }
        div().w_full().min_w_0().opacity(alpha).child(self.content)
    }
}

fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (a, b) = (Rgba::from(from), Rgba::from(to));
    let at = |a: f32, b: f32| a + (b - a) * t;
    Rgba { r: at(a.r, b.r), g: at(a.g, b.g), b: at(a.b, b.b), a: at(a.a, b.a) }.into()
}

/// The colour a status dot is drawn in, and the change it is in the middle of.
struct Shade {
    state: u8,
    from: Hsla,
    shown: Hsla,
    since: Option<Instant>,
}

impl Shade {
    fn new(state: u8, color: Hsla) -> Self {
        Self { state, from: color, shown: color, since: None }
    }

    /// The colour at `now`, and whether it is still on its way. Only a change of `state` moves it, so a change of theme
    /// is taken at once, and a change during another goes on from the colour drawn.
    fn step(&mut self, state: u8, color: Hsla, now: Instant, span: Duration, still: bool) -> (Hsla, bool) {
        if state != self.state {
            self.state = state;
            self.from = self.shown;
            self.since = Some(now);
        }
        let part = self.since.map_or(1.0, |since| now.saturating_duration_since(since).as_secs_f32() / span.as_secs_f32());
        let moving = part < 1.0 && !still;
        if !moving {
            self.since = None;
        }
        self.shown = if moving { mix(self.from, color, ease_in_out(part)) } else { color };
        (self.shown, moving)
    }
}

/// A status dot whose colour follows its state.
#[derive(IntoElement)]
pub struct StateDot {
    id: ElementId,
    state: u8,
    color: Hsla,
}

/// `status_dot` for the state numbered `state`. A dot drawn for the first time, or again after it was off screen, has
/// its colour at once.
pub fn state_dot(id: impl Into<ElementId>, state: u8, color: Hsla) -> StateDot {
    StateDot { id: id.into(), state, color }
}

impl RenderOnce for StateDot {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (state, color) = (self.state, self.color);
        let shade = window.use_keyed_state(self.id, cx, |_, _| Shade::new(state, color));
        let reduced = cx.reduce_motion();
        let (color, moving) = shade.update(cx, |shade, _| shade.step(state, color, Instant::now(), Follow::STATE.length, reduced));
        if moving {
            window.request_animation_frame();
        }
        status_dot(color)
    }
}

/// A mark that fades in when it starts to apply and out when it stops.
#[derive(IntoElement)]
pub struct Presence {
    id: ElementId,
    shown: bool,
    mark: Div,
}

/// `mark` while `shown`, fading on each change. What is there from the first frame does not fade.
pub fn presence(id: impl Into<ElementId>, shown: bool, mark: Div) -> Presence {
    Presence { id: id.into(), shown, mark }
}

impl RenderOnce for Presence {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tween = window.use_keyed_state(self.id, cx, |_, _| Tween::new(Follow::BADGE));
        let target = if self.shown { 1.0 } else { 0.0 };
        let alpha = tween.update(cx, |tween, cx| tween.value(target, window, cx));
        if alpha > 0.0 {
            self.mark.opacity(alpha)
        } else {
            div()
        }
    }
}

/// The icon of a button that shows one of two: they cross-fade.
#[derive(IntoElement)]
pub(crate) struct SwapIcon {
    pub(crate) id: ElementId,
    pub(crate) from: Lucide,
    pub(crate) to: Lucide,
    pub(crate) swapped: bool,
    pub(crate) size: f32,
}

impl RenderOnce for SwapIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tween = window.use_keyed_state(self.id, cx, |_, _| Tween::new(Follow::STATE));
        let target = if self.swapped { 1.0 } else { 0.0 };
        let instant = still(window, cx);
        let u = tween.update(cx, |tween, cx| {
            if instant {
                tween.reset();
            }
            tween.value(target, window, cx)
        });
        let side = px(self.size);
        // No colour of its own: it takes the button's, as the icon of any button does.
        let icon = |name| Icon::new(name).size(side);
        let layer = |name, alpha: f32| div().absolute().top_0().left_0().size(side).opacity(alpha).child(icon(name));
        let room = div().relative().flex_shrink_0().size(side);
        if u <= 0.0 {
            room.child(layer(self.from, 1.0))
        } else if u >= 1.0 {
            room.child(layer(self.to, 1.0))
        } else {
            room.child(layer(self.from, 1.0 - u)).child(layer(self.to, u))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPAN: Duration = Duration::from_millis(120);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_chevron_without_a_recent_press_stands_where_its_state_says() {
        let now = Instant::now();
        assert_eq!(openness(true, None, now, SPAN), 1.0);
        assert_eq!(openness(false, None, now, SPAN), 0.0);
        assert_eq!(openness(true, Some((now, None)), now + SPAN, SPAN), 1.0);
        assert_eq!(openness(false, Some((now, None)), now + ms(500), SPAN), 0.0);
    }

    #[test]
    fn a_second_press_turns_the_chevron_back_from_the_angle_drawn() {
        let start = Instant::now();
        let first = next_press(None, start);
        assert_eq!(openness(true, Some(first), start, SPAN), 0.0);
        let turn = start + ms(30);
        let drawn = openness(true, Some(first), turn, SPAN);
        assert!(drawn > 0.0 && drawn < 0.5);
        let back = openness(false, Some(next_press(Some(first), turn)), turn, SPAN);
        assert!((back - drawn).abs() < 1e-5, "{back} is not {drawn}");
        assert_eq!(openness(false, Some(next_press(Some(first), turn)), turn + ms(30), SPAN), 0.0);
    }

    #[test]
    fn only_what_a_press_opened_a_moment_ago_fades_and_it_ends_opaque() {
        let (start, rise) = (Instant::now(), ms(180));
        assert_eq!(unfold_alpha(None, start, rise), 1.0, "open before anyone pressed it");
        assert_eq!(unfold_alpha(Some((start, None)), start, rise), 0.0);
        assert!((unfold_alpha(Some((start, None)), start + ms(90), rise) - 0.5).abs() < 1e-6);
        assert_eq!(unfold_alpha(Some((start, None)), start + rise, rise), 1.0, "a row scrolled back to asks for no frames");
    }

    #[test]
    fn a_dot_changes_colour_over_the_span_and_goes_on_from_what_is_drawn() {
        let (red, green, start) = (gpui::red(), gpui::green(), Instant::now());
        let mut shade = Shade::new(0, red);
        assert_eq!(shade.step(0, red, start, SPAN, false), (red, false));
        assert_eq!(shade.step(1, green, start, SPAN, false), (red.into_rgba_round_trip(), true));
        let (half, moving) = shade.step(1, green, start + ms(60), SPAN, false);
        assert!(moving && half != red && half != green);
        assert_eq!(shade.step(0, red, start + ms(60), SPAN, false), (half.into_rgba_round_trip(), true));
        assert_eq!(shade.step(0, red, start + ms(180), SPAN, false), (red, false));
        assert_eq!(shade.step(1, green, start + ms(200), SPAN, true), (green, false), "reduced motion");
        assert_eq!(shade.step(1, red, start + ms(200), SPAN, false), (red, false), "a new theme is taken at once");
    }

    trait RoundTrip {
        fn into_rgba_round_trip(self) -> Self;
    }

    impl RoundTrip for Hsla {
        fn into_rgba_round_trip(self) -> Self {
            mix(self, self, 0.0)
        }
    }
}
