//! The store's side of the sidebar's view (FUG-693): the menu's choice is shown at once and kept with the app's
//! preferences, and what the preferences hold is followed.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use fugue_hostlink::{Recency, SidebarView};
use gpui::{Context, Task};

use crate::clock::Clock;
use crate::session_tree_model::Signal;
use crate::session_tree_view_state::until_midnight_ms;
use crate::store::SessionStore;

/// How long the keyboard holds the order after its last key in the list.
pub const KEY_HOLD: Duration = Duration::from_secs(5);
/// How long the pointer over the list holds it after it last moved.
pub const POINTER_HOLD: Duration = Duration::from_secs(60);

/// The timers of the sidebar's view: what ends a hold, and what reads "Today" again.
#[derive(Default)]
pub(crate) struct ViewTimers {
    holds: HashMap<(u64, bool), Hold>,
    midnight: Option<Task<()>>,
}

/// Until when a holder holds, and the timer that lets go then.
struct Hold {
    until: Instant,
    _timer: Task<()>,
}

impl SessionStore {
    /// The person chose a view in the menu.
    pub fn set_sidebar_view(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        self.preferences.update(cx, |preferences, cx| preferences.set_sidebar_view(view, cx));
        self.show_sidebar_view(view, cx);
    }

    /// The preferences were read or stored: the tree shows what they say, when they can be trusted.
    pub(crate) fn follow_sidebar_view(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.preferences.read(cx).state().sidebar_view() {
            self.show_sidebar_view(view, cx);
        }
    }

    fn show_sidebar_view(&mut self, view: SidebarView, cx: &mut Context<Self>) {
        let reads = self.tree.set_view(view);
        self.reads(reads, cx);
        self.watch_midnight(cx);
        cx.notify();
    }

    /// While "Today" is chosen the lists are read again at the person's midnight, when another day begins.
    fn watch_midnight(&mut self, cx: &mut Context<Self>) {
        if self.tree.view().recency != Recency::Today {
            self.view_timers.midnight = None;
        } else if self.view_timers.midnight.is_none() {
            self.view_timers.midnight = Some(cx.spawn(async move |this, cx| loop {
                let left = Duration::from_millis(until_midnight_ms(Clock::system()));
                cx.background_executor().timer(left).await;
                let read = this.update(cx, |store, cx| {
                    let reads = store.tree.signal(Signal::Trees);
                    store.reads(reads, cx);
                });
                if read.is_err() {
                    return;
                }
            }));
        }
    }

    /// A tree that goes holds nothing any more.
    pub fn tree_let_go(&mut self, view: u64, cx: &mut Context<Self>) {
        self.tree_hold((view, false), false, cx);
        self.tree_hold((view, true), false, cx);
    }

    /// The pointer or the keyboard came to a tree, or did something in it (`on`): the hold lasts from now, for
    /// `KEY_HOLD` or `POINTER_HOLD`. Else it left. See `TreeState::hold`.
    pub fn tree_hold(&mut self, holder: (u64, bool), on: bool, cx: &mut Context<Self>) {
        if !on {
            self.view_timers.holds.remove(&holder);
        } else {
            let lasts = if holder.1 { KEY_HOLD } else { POINTER_HOLD };
            let until = cx.background_executor().now() + lasts;
            match self.view_timers.holds.get_mut(&holder) {
                // The timer that runs reads the new end when it wakes.
                Some(hold) => hold.until = until,
                None => {
                    let _timer = cx.spawn(async move |this, cx| {
                        while let Ok(Some(left)) = this.update(cx, |store, cx| store.hold_left(holder, cx)) {
                            cx.background_executor().timer(left).await;
                        }
                    });
                    self.view_timers.holds.insert(holder, Hold { until, _timer });
                }
            }
        }
        self.apply_hold(holder, on, cx);
    }

    /// What is left of a hold; one that is over is let go.
    fn hold_left(&mut self, holder: (u64, bool), cx: &mut Context<Self>) -> Option<Duration> {
        let until = self.view_timers.holds.get(&holder)?.until;
        let left = until.saturating_duration_since(cx.background_executor().now());
        if left.is_zero() {
            self.tree_hold(holder, false, cx);
            return None;
        }
        Some(left)
    }

    fn apply_hold(&mut self, holder: (u64, bool), on: bool, cx: &mut Context<Self>) {
        let rev = self.tree.rev();
        self.tree.hold(holder, on);
        if self.tree.rev() != rev {
            cx.notify();
        }
    }
}
