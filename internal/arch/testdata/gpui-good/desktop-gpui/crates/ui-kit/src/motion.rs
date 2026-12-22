//! The kit is where animations are built.
use gpui::{Animation, AnimationExt as _};

fn fade(el: Div) {
    el.with_animation("a", Animation::new(length), |el, t| el.opacity(t));
}

fn by_hand(window: &mut Window) {
    window.request_animation_frame();
}
