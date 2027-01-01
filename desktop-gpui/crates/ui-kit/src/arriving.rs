//! Words that took the place of other words come in by opacity, as the header of a running work group does when its
//! step changes. What stood there goes at once, so two lines are never drawn over each other.
//!
//! Owner: the Kit layer. Callers: `fugue-module-session`.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, AnyElement, App, ElementId, SharedString, Window};

use crate::appear::fade_alpha;
use crate::motion::motion_off;
use crate::timing::WORDS_ARRIVE;

/// The words a line shows, and since when, if they are still coming in.
struct Words {
    words: SharedString,
    since: Option<Instant>,
}

impl Words {
    fn new(words: SharedString) -> Self {
        Self { words, since: None }
    }

    /// How opaque `words` are at `now`. Words that differ from those held start from nothing.
    fn step(&mut self, words: &SharedString, now: Instant, rise: Duration) -> f32 {
        if *words != self.words {
            self.words = words.clone();
            self.since = Some(now);
        }
        let alpha = self.since.map_or(1.0, |since| fade_alpha(now.saturating_duration_since(since), Duration::ZERO, rise));
        if alpha >= 1.0 {
            self.since = None;
        }
        alpha
    }
}

/// `content`, which says `words`.
#[derive(IntoElement)]
pub struct Arriving {
    id: ElementId,
    words: SharedString,
    content: AnyElement,
}

/// `content` fades in each time `words` change. What is there when it is first drawn, or drawn again after it was off
/// screen, is there at once.
pub fn arriving(id: impl Into<ElementId>, words: SharedString, content: impl IntoElement) -> Arriving {
    Arriving { id: id.into(), words, content: content.into_any_element() }
}

impl RenderOnce for Arriving {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let words = self.words;
        let held = window.use_keyed_state(self.id, cx, |_, _| Words::new(words.clone()));
        let now = cx.background_executor().now();
        let still = motion_off(window, cx);
        let alpha = held.update(cx, |held, _| {
            // Stepped without motion too, and done with: words shown whole do not fade when motion comes back.
            let alpha = held.step(&words, now, WORDS_ARRIVE);
            if still {
                held.since = None;
                return 1.0;
            }
            alpha
        });
        if alpha < 1.0 {
            window.request_animation_frame();
        }
        div().min_w_0().opacity(alpha).child(self.content)
    }
}

#[cfg(test)]
#[path = "arriving_tests.rs"]
mod tests;
