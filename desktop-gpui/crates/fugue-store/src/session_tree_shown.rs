//! The sidebar's selection and the sessions shown in slots (FUG-435). The selection is the highlighted row, the session
//! of the active Session slot. Every shown session is pinned in each tree read, so the host lists it even when the filter
//! or a closed fold would hide its row (a slot keeps its title and workspace), and a shown session the host stops
//! listing is noticed, so its slot can fall back to its placeholder.

use crate::session_tree_model::{Read, Signal, TreeState, SEEN_CAP};

/// The sessions shown in slots, and those of them the host has listed at least once.
#[derive(Default)]
pub(crate) struct Shown {
    ids: Vec<String>,
    listed: Vec<String>,
}

impl TreeState {
    /// The workspace of a session that is closed, if the sidebar holds it.
    fn closed_workspace_of(&self, id: &str) -> Option<String> {
        self.find_session(id).filter(|(_, row)| row.closed).map(|(ws, _)| ws.id.clone())
    }

    /// Opens a session: it is the selection from now on and is reported as pinned and seen. A closed session
    /// (this one or the one left) is read again, because the host keeps a closed selection in the open part.
    pub fn select(&mut self, id: &str) -> Vec<Read> {
        let mut again: Vec<String> = self.selected.iter().chain([&id.to_owned()]).filter_map(|s| self.closed_workspace_of(s)).collect();
        again.sort();
        again.dedup();
        self.selected = Some(id.to_owned());
        self.touch();
        self.seen.retain(|s| s != id);
        self.seen.push(id.to_owned());
        let excess = self.seen.len().saturating_sub(SEEN_CAP);
        self.seen.drain(..excess);
        let mut out = Vec::new();
        for ws in again {
            self.read_workspace(&ws, &mut out);
        }
        out
    }

    /// No session is the selection (the active slot is not a Session slot).
    pub fn clear_selection(&mut self) {
        if self.selected.take().is_some() {
            self.touch();
        }
    }

    /// The sessions the slots show now. A change reads the trees again, so the host pins the new set.
    pub fn set_shown(&mut self, ids: &[String]) -> Vec<Read> {
        if self.shown.ids == ids {
            return Vec::new();
        }
        self.shown.ids = ids.to_vec();
        self.shown.listed.retain(|id| ids.contains(id));
        self.signal(Signal::Trees)
    }

    /// What every tree read pins: the selection and each shown session.
    pub(crate) fn pinned(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.shown.ids.clone();
        if let Some(id) = self.selected.as_ref().filter(|id| !ids.contains(id)) {
            ids.push(id.clone());
        }
        ids
    }

    /// True when what is listed is the whole truth: no filter, no read in flight or waiting, every workspace read and
    /// its last answer a success.
    fn listing_is_complete(&self) -> bool {
        self.query.is_empty()
            && self.pending == 0
            && !self.dirty
            && !self.dirty_workspaces
            && !self.settling
            && !self.workspaces.is_empty()
            && self.workspaces.iter().all(|ws| ws.tree.is_some() && !ws.stale)
    }

    /// The shown sessions the host no longer lists. Only a session that was listed before can be gone (a session a draft
    /// just started is not listed yet), and only from a complete listing, never from a filter or an unread workspace.
    pub fn reap(&mut self) -> Vec<String> {
        let complete = self.listing_is_complete();
        let mut gone = Vec::new();
        for id in self.shown.ids.clone() {
            let listed = self.find_session(&id).is_some();
            let known = self.shown.listed.contains(&id);
            match (listed, known, complete) {
                (true, false, _) => self.shown.listed.push(id),
                (false, true, true) => gone.push(id),
                _ => {}
            }
        }
        self.shown.listed.retain(|id| !gone.contains(id));
        gone
    }
}

#[cfg(test)]
#[path = "session_tree_shown_tests.rs"]
mod tests;
