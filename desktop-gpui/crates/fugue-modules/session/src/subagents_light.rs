//! What of the Subagents slot's open run shimmers in a frame (FUG-706).

use fugue_store::{Lit, Shimmer};
use gpui::{Context, Window};

use super::SubagentsSlotView;

impl SubagentsSlotView {
    /// Where the open run sweeps in this frame; no list and no locked run shimmers.
    pub(super) fn light(&mut self, window: &Window, cx: &mut Context<Self>) {
        let state = self.store.read(cx).state();
        let open = !state.locked() && state.selected_run().is_some();
        let pending = state.session().is_some_and(|id| self.approvals.read(cx).state().for_session(id).next().is_some());
        let place = if open { self.transcript.read(cx).run_shimmer(state.detail_rows(), pending) } else { Shimmer::None };
        let shimmers = (place != Shimmer::None && !cx.reduce_motion()).then(|| place.clone());
        self.lit = Lit::new(place, self.sweep.follow(shimmers, !window.is_window_active(), |this: &mut Self| &mut this.sweep, cx));
    }
}
