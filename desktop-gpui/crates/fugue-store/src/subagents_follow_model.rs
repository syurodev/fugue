//! What a slot's own state takes from the session's one, and what is asked again after the link was away (FUG-712).

use super::{SubagentsPhase, SubagentsRead, SubagentsState};

impl SubagentsState {
    /// The state of one more slot of `source`'s session, on its list and with no run open.
    pub(crate) fn follower_of(source: &Self) -> Self {
        let mut state = Self {
            session: source.session.clone(),
            follower: true,
            list: source.list.clone(),
            list_phase: source.list_phase,
            vault_locked: source.vault_locked,
            task_controls: source.task_controls.clone(),
            ..Self::default()
        };
        state.detail_rows.set_locked(state.vault_locked);
        state
    }

    /// Whether the open run is known to have ended. One the list does not name yet counts as running.
    pub(crate) fn run_over(&self) -> bool {
        self.selected_run().is_some_and(|run| !run.is_active())
    }

    /// The session's list as just read. A run this says has ended is read once more, for its last rows.
    pub(crate) fn take_list(&mut self, source: &Self) -> Vec<SubagentsRead> {
        self.list = source.list.clone();
        self.list_phase = source.list_phase;
        // A run that is at work again gets a last read when it ends again.
        self.settled &= self.run_over();
        if self.selected_id.is_none() || !self.run_over() || self.settled {
            return Vec::new();
        }
        match self.detail_inflight {
            Some(_) if !self.asked_over => {
                self.detail_dirty = true;
                Vec::new()
            }
            Some(_) => Vec::new(),
            None => self.refresh_detail(),
        }
    }

    /// Whether the answer with this tag is the one this state waits for.
    pub(crate) fn expects(&self, tag: u64) -> bool {
        self.detail_inflight.is_some_and(|(waited, _)| waited == tag)
    }

    /// The link came back: nothing sent before it will answer, and what failed while it was away is asked again.
    pub(crate) fn reask(&mut self) -> Vec<SubagentsRead> {
        (self.list_inflight, self.detail_inflight) = (None, None);
        (self.list_dirty, self.detail_dirty, self.settled) = (false, false, false);
        if self.list_phase == SubagentsPhase::Failed {
            self.list_phase = SubagentsPhase::Loading;
        }
        if self.detail_phase == SubagentsPhase::Failed {
            self.detail_phase = SubagentsPhase::Loading;
        }
        self.on_transcript_event()
    }
}
