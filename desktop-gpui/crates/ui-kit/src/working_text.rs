//! The words that say an agent is working (ui-kit §3.7): one sweep of the Kit's shimmer every four seconds, still text
//! between sweeps and everywhere else. A view holds a `SweepClock`; its timer asks for a redraw at the start and the end
//! of a sweep only, so the rest between two asks for no frame.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{div, AnyElement, Context, SharedString, Task};
use gpui_component::shimmer::ShimmerText;

/// How long one sweep runs.
const SWEEP: Duration = Duration::from_millis(1200);
/// From the start of one sweep to the start of the next.
const CYCLE: Duration = Duration::from_millis(4000);

/// `text` in the parent's type, sweeping while `sweep` names the sweep that runs. A new number starts a new sweep; a
/// change of the words does not.
pub fn working_text(id: &'static str, text: impl Into<SharedString>, sweep: Option<u64>) -> AnyElement {
    let text = text.into();
    match sweep {
        Some(sweep) => ShimmerText::new(text).id((id, sweep)).once(true).duration(SWEEP).into_any_element(),
        None => div().min_w_0().child(text).into_any_element(),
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
    /// place sweeps at once. Returns the number of the sweep that runs, `None` in the rest between two.
    pub fn follow<V: 'static>(&mut self, place: Option<P>, clock: fn(&mut V) -> &mut Self, cx: &mut Context<V>) -> Option<u64> {
        match place {
            None => self.running = None,
            Some(place) => match &mut self.running {
                Some(running) if running.place == place => running.drawn = true,
                _ => {
                    self.sweeps += 1;
                    self.running = Some(Running { place, sweeping: true, drawn: true, _timer: Self::timer(clock, cx) });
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
            cx.background_executor().timer(SWEEP).await;
            let rest = view.update(cx, |view, cx| {
                if let Some(running) = &mut clock(view).running {
                    running.sweeping = false;
                }
                cx.notify();
            });
            if rest.is_err() {
                break;
            }
            cx.background_executor().timer(CYCLE - SWEEP).await;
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
