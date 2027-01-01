//! What a press opens and closes. Opened, it grows from nothing and fades in; closed, it stays drawn while its height
//! goes, so it is rolled up instead of vanishing. Either way it pushes or pulls what is under it, inside its row and
//! out (`grow.rs`). Owner: the Kit layer. Callers: `fugue-module-session`.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, Window};

use crate::appear::{fade_alpha, fade_time};
use crate::grow::{instant, Height};
use crate::state_change::{still, Press};

/// How long after a press what it closed is still built, so that it can leave. Longer than it takes to leave, which
/// is measured on the element's own clock.
const LEAVING: Duration = Duration::from_secs(1);
/// How long after a press a block first drawn open counts as opened by it. A row that a scroll brings back later is
/// drawn open at once.
const OPENING: Duration = Duration::from_millis(500);

/// Whether what `press` opens and closes is to be built: while it is open, and for a moment after it was closed.
pub fn in_sight(open: bool, press: Option<Press>) -> bool {
    open || press.is_some_and(|(at, _)| at.elapsed() < LEAVING)
}

/// How opaque an open block is drawn. One shown whole, as a key or a window behind shows it, stays whole until the
/// next press: it must not fade out and in again.
fn shown_alpha(whole: &mut Option<Instant>, press: Option<Press>, still: bool, now: Instant, rise: Duration) -> f32 {
    let at = press.map(|(at, _)| at);
    if still {
        *whole = at;
    }
    if *whole == at {
        1.0
    } else {
        unfold_alpha(press, now, rise)
    }
}

/// What is held of one block from one draw to the next.
struct Held {
    height: Height,
    /// The press it was last shown whole for.
    whole: Option<Instant>,
}

/// What a press opened.
#[derive(IntoElement)]
pub struct Unfold {
    id: ElementId,
    open: bool,
    content: AnyElement,
    press: Option<Press>,
}

/// `content` under `id`, which names the same block from one draw to the next: grown and faded in if `press` opened it
/// a moment ago, and rolled up when it is closed. What arrives in it later slides without fading it again. Build it
/// only while `in_sight`.
pub fn unfold(id: impl Into<ElementId>, open: bool, content: impl IntoElement, press: Option<Press>) -> Unfold {
    Unfold { id: id.into(), open, content: content.into_any_element(), press }
}

/// How opaque what `press` opened is at `now`. Below 1 it is still coming in.
fn unfold_alpha(press: Option<Press>, now: Instant, rise: Duration) -> f32 {
    press.map_or(1.0, |(at, _)| fade_alpha(now.saturating_duration_since(at), Duration::ZERO, rise))
}

impl RenderOnce for Unfold {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (open, press, name) = (self.open, self.press, self.id.to_string());
        let now = cx.background_executor().now();
        let pressed = open && press.is_some_and(|(at, _)| at.elapsed() < OPENING);
        let held = window.use_keyed_state(self.id, cx, |_, _| Held { height: Height::new(now, pressed), whole: None });
        let at_once = instant(window, cx);
        // Closed: nothing is left to draw of one first met closed, as a row that a scroll brings back is.
        if !open && (at_once || held.read(cx).height.natural().is_none()) {
            // Closed at once: the height it was open at is forgotten, or a later draw would roll it up from there.
            if at_once {
                held.update(cx, |held, _| held.height = Height::new(now, true));
            }
            return div();
        }
        let keyboard = still(window, cx);
        held.update(cx, |held, cx| {
            let drawn = held.height.step(!open, at_once, now, window);
            drawn.count(cx);
            let alpha = if open {
                shown_alpha(&mut held.whole, press, keyboard, Instant::now(), fade_time(cx))
            } else {
                if drawn.height.unwrap_or_default() <= gpui::px(0.0) && !drawn.moving {
                    return div();
                }
                // Rolled up and not faded: faded text goes before its room does, and leaves a hole that then closes.
                1.0
            };
            if open && alpha < 1.0 {
                window.request_animation_frame();
            }
            held.height.block(drawn, self.content, cx).debug_selector(move || name).min_w_0().opacity(alpha)
        })
    }
}

#[cfg(test)]
#[path = "unfold_tests.rs"]
mod tests;
