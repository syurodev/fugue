//! A module that builds its own motion.
use gpui::{Animation, AnimationExt as _};
use gpui_component::{
    animation::ease_out_cubic,
};
pub(crate) use gpui::Animation as Anim;
pub(super) use gpui::SpringAnimation;
use gpui_base::{Sequence, Keyframes};
use gpui_base::{Timing, MotionReveal};
use gpui_base::*;
pub(in crate::view) use gpui_component::*;
use gpui_base as base;
use gpui_base::{self as kit};
pub use ::gpui_base::Presence;

fn draw(el: Div, window: &mut Window, cx: &App) {
    // Lines 18 to 34 each build or drive motion.
    let fade = Animation::new(Duration::from_millis(100));
    let raw = Animation { duration, oneshot: true };
    let drawn = el.with_animation("a", fade, |el, t| el.opacity(t));
    let many = el.with_animations("b", steps, |el, _, t| el.opacity(t));
    let sprung = el.with_spring("c", SpringAnimation::new(1.0), |el, t| el.opacity(t));
    let typed = el.with_spring::<f32>("c", spring, |el, t| el.opacity(t));
    let moved = el.with_transition("d", |el, t| el.opacity(t));
    window.request_animation_frame();
    window.on_next_frame(|window, _| window.refresh());
    let config = SpringConfig::default();
    let effect = EffectTransition::new(length).apply(el, "d");
    let value = gpui_base::transition("e", target, Transition::new(length), window, cx);
    let spring = Spring::new(length);
    let presence = gpui_base::Presence::new("f", true);
    let frames = animate_keyframes("g", keyframes, window, cx);
    let curve = gpui_base::motion::Easing::Linear;
    let sequence = gpui_base :: Sequence::new(steps);
    // Animation::new in a comment is not a call, and neither is "request_animation_frame()" in a string.
    let words = "el.with_animation(Animation::new)";
    let kit = ui_kit::fade_in(el, "f", length, |t| t);
    gpui_base::set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
    let reduced = cx.reduce_motion();
}
