//! Fugue's hand-built motion (FUG-571). Only `ui-kit` may build an animation (`internal/arch` enforces it for
//! the whole crate) and its helpers live here and in `morph.rs`; the Kit's own components animate by themselves and are not wrapped.
//!
//! Every helper here goes through GPUI's animation element, which draws the final state and schedules no
//! frames while `App::reduce_motion` is set. A new helper keeps to that. Durations and easings for new motion
//! are the Kit's `theme().motion_tokens()`; this crate defines no second set.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{Animation, AnimationExt as _, AnyElement, Div, ElementId};

/// Draws `element` once through `length`, with `opacity(t)` (`t` runs 0 to 1, linearly) as its opacity. The
/// animation is kept per `id`: the same id with the same length continues, it does not start again.
pub fn fade_in(element: Div, id: impl Into<ElementId>, length: Duration, opacity: impl Fn(f32) -> f32 + 'static) -> AnyElement {
    element.with_animation(id, Animation::new(length), move |el, t| el.opacity(opacity(t))).into_any_element()
}
