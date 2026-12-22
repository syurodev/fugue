//! A module that builds its own motion.
use gpui::{Animation, AnimationExt as _};
use gpui_component::{
    animation::ease_out_cubic,
};

fn draw(el: Div, cx: &App) {
    let fade = Animation::new(Duration::from_millis(100));
    let drawn = el.with_animation("a", fade, |el, t| el.opacity(t));
    let many = el.with_animations("b", steps, |el, _, t| el.opacity(t));
    let sprung = el.with_spring("c", SpringAnimation::new(1.0), |el, t| el.opacity(t));
    let config = SpringConfig::default();
    let effect = EffectTransition::new(length).apply(el, "d");
    let value = gpui_base::transition("e", target, Transition::new(length), window, cx);
    let spring = Spring::new(length);
    // Animation::new in a comment is not a call, and neither is "with_animation(" in a string.
    let words = "el.with_animation(Animation::new)";
    let kit = ui_kit::fade_in(el, "f", length, |t| t);
    set_reduce_motion_preference(ReduceMotionPreference::Reduce, cx);
    let reduced = cx.reduce_motion();
}
