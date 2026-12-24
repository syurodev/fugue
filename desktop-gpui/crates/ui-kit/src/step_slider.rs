//! A slider with one stop per level (FUG-607): the Kit's unstyled slider (keys, pointer and drag, accessibility) drawn
//! as a pill with a dot at each stop and a round thumb.

use gpui::prelude::*;
use gpui::{div, relative, App, Entity, FocusHandle, SharedString, Window};
use gpui_base::slider::{Slider, SliderIndicator, SliderState, SliderTrack};

use crate::px;
use crate::theme::Tokens;

const TRACK_H: f32 = 20.0;
const THUMB: f32 = 16.0;
const DOT: f32 = 4.0;
/// The room the slider takes: its whole height answers the pointer.
pub const STEP_SLIDER_H: f32 = 28.0;

/// What one slider shows.
pub struct Steps {
    pub stops: usize,
    /// Where the thumb is, in stops: a fraction while it travels.
    pub at: f32,
    pub disabled: bool,
    /// The accessible name, with the level in it.
    pub label: SharedString,
}

pub fn step_slider(state: &Entity<SliderState>, focus: &FocusHandle, steps: Steps, window: &Window, cx: &App) -> impl IntoElement {
    let Steps { stops, at, disabled, label } = steps;
    let t = Tokens::of(cx);
    let last = stops.saturating_sub(1).max(1) as f32;
    let ring = focus.is_focused(window) && window.last_input_was_keyboard();
    let dots = (0..stops).map(|ix| {
        div()
            .absolute()
            .top(px((TRACK_H - DOT) / 2.0))
            .left(relative(ix as f32 / last))
            .ml(px(-DOT / 2.0))
            .size(px(DOT))
            .rounded_full()
            .bg(t.fg_muted)
    });
    let thumb = div()
        .absolute()
        .top(px((TRACK_H - THUMB) / 2.0))
        .left(relative((at / last).clamp(0.0, 1.0)))
        .ml(px(-THUMB / 2.0))
        .size(px(THUMB))
        .rounded_full()
        .bg(if disabled { t.fg_muted } else { t.fg });
    let inner = SliderIndicator::new(state).relative().w_full().h_full().children(dots).child(thumb);
    let pill = div()
        .w_full()
        .h(px(TRACK_H))
        .px(px(THUMB / 2.0 + 2.0))
        .rounded_full()
        .bg(t.panel_hover)
        .border_1()
        .border_color(if ring { t.status_info } else { gpui::transparent_black() })
        .child(inner);
    let track = SliderTrack::new(state).disabled(disabled).w_full().h(px(STEP_SLIDER_H)).flex().items_center().child(pill);
    Slider::new(state).track_focus(focus).disabled(disabled).accessibility_label(label).w_full().child(track)
}
