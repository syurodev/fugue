//! The words that say an agent is working (ui-kit §3.7): one sweep of the Kit's shimmer every four seconds, still text
//! between sweeps and everywhere else. A view holds a `SweepClock`; its timer asks for a redraw at the start and the end
//! of a sweep only, so the rest between two asks for no frame. In a window that is not in front a sweep is half as
//! fast, so that it still reads at the few frames such a window gets (`timing::FRAME_BEHIND`).

use std::time::Duration;

use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, ElementId, SharedString, Task, Window};
use gpui_component::shimmer::ShimmerText;

/// How long one sweep runs.
const SWEEP: Duration = Duration::from_millis(1200);
/// How long one runs in a window that is not in front.
const SWEEP_BEHIND: Duration = Duration::from_millis(2400);

fn sweep_length(behind: bool) -> Duration {
    if behind {
        SWEEP_BEHIND
    } else {
        SWEEP
    }
}

/// From the start of one sweep to the start of the next.
const CYCLE: Duration = Duration::from_millis(4000);

/// `text` in the parent's type, sweeping while `sweep` names the sweep that runs. A new number starts a new sweep; a
/// change of the words does not.
pub fn working_text(id: &'static str, text: impl Into<SharedString>, sweep: Option<u64>) -> AnyElement {
    let text = text.into();
    match sweep {
        Some(sweep) => Sweeping { id, text, sweep }.into_any_element(),
        None => div().min_w_0().child(text).into_any_element(),
    }
}

/// How long the sweep `sweep` of `id` runs: by where its window stood when it was first drawn, until it ends. Its
/// clock's timer cuts it off by that length, so a change of front on the way must not stretch or hurry it.
fn held_length(id: &'static str, sweep: u64, window: &mut Window, cx: &mut App) -> Duration {
    let key = ElementId::NamedInteger(format!("{id}-length").into(), sweep);
    *window.use_keyed_state(key, cx, |window, _| sweep_length(!window.is_window_active())).read(cx)
}

#[derive(IntoElement)]
struct Sweeping {
    id: &'static str,
    text: SharedString,
    sweep: u64,
}

impl RenderOnce for Sweeping {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let length = held_length(self.id, self.sweep, window, cx);
        ShimmerText::new(self.text).id((self.id, self.sweep)).once(true).duration(length)
    }
}

/// When the one place that shimmers sweeps. It has a timer only while there is such a place.
pub struct SweepClock<P> {
    running: Option<Running<P>>,
    /// Sweeps started so far, so that no two share an element id.
    sweeps: u64,
}

struct Running<P> {
    place: P,
    sweeping: bool,
    /// How long a sweep runs, by where the window stood when the view was last drawn.
    length: Duration,
    /// The view was drawn since the last sweep started.
    drawn: bool,
    /// Dropped with the clock, so the timer stops with its view.
    _timer: Task<()>,
}

impl<P> Default for SweepClock<P> {
    fn default() -> Self {
        Self { running: None, sweeps: 0 }
    }
}

impl<P: PartialEq + 'static> SweepClock<P> {
    /// Called as the view renders, with the place that shimmers now (`None`: none does, or motion is reduced). A new
    /// place sweeps at once, and `behind` says its window is not in front. Returns the number of the sweep that runs,
    /// `None` in the rest between two.
    pub fn follow<V: 'static>(
        &mut self,
        place: Option<P>,
        behind: bool,
        clock: fn(&mut V) -> &mut Self,
        cx: &mut Context<V>,
    ) -> Option<u64> {
        let length = sweep_length(behind);
        match place {
            None => self.running = None,
            Some(place) => match &mut self.running {
                Some(running) if running.place == place => (running.drawn, running.length) = (true, length),
                _ => {
                    self.sweeps += 1;
                    self.running = Some(Running { place, sweeping: true, length, drawn: true, _timer: Self::timer(clock, cx) });
                }
            },
        }
        self.running.as_ref().filter(|running| running.sweeping).map(|_| self.sweeps)
    }

    /// Whether a timer is held.
    #[cfg(test)]
    fn is_running(&self) -> bool {
        self.running.is_some()
    }

    fn timer<V: 'static>(clock: fn(&mut V) -> &mut Self, cx: &mut Context<V>) -> Task<()> {
        cx.spawn(async move |view, cx| loop {
            let Ok(Some(length)) = view.update(cx, |view, _| clock(view).running.as_ref().map(|running| running.length)) else { break };
            cx.background_executor().timer(length).await;
            let rest = view.update(cx, |view, cx| {
                if let Some(running) = &mut clock(view).running {
                    running.sweeping = false;
                }
                cx.notify();
            });
            if rest.is_err() {
                break;
            }
            cx.background_executor().timer(CYCLE - length).await;
            let again = view.update(cx, |view, cx| {
                cx.notify();
                clock(view).next()
            });
            if !matches!(again, Ok(true)) {
                break;
            }
        })
    }

    /// Starts the next sweep. A view that was not drawn through a whole cycle gives its timer up; drawn again, it sweeps
    /// at once.
    fn next(&mut self) -> bool {
        match &mut self.running {
            Some(running) if running.drawn => {
                (running.drawn, running.sweeping) = (false, true);
                self.sweeps += 1;
                true
            }
            _ => {
                self.running = None;
                false
            }
        }
    }
}

#[cfg(test)]
#[path = "working_text_tests.rs"]
mod tests;
