//! The sidebar's selection and the sessions shown in slots (FUG-435). The selection is the highlighted row, the session
//! of the active Session slot. Every shown session is pinned in each tree read, so the host lists it while no filter
//! is typed, below "Show more" when it is older than the list reaches; a filter hides rows whatever is pinned, so the title and workspace name of each
//! shown session are remembered while it is listed, and a slot uses them when its row is not. A shown session the host
//! stops listing is noticed, so its slot can fall back to its placeholder.

use crate::session_tree_model::{Read, Signal, TreeState};

/// What the tree remembers of the sessions shown in slots: at most one entry each, so it is as small as the grid.
#[derive(Default)]
pub(crate) struct Shown {
    ids: Vec<String>,
    /// The last title and workspace name seen for a shown session; having one means the host listed it.
    labels: Vec<(String, (String, String))>,
    /// A shown session missing from a complete listing, with the answer number of each workspace at that time: it is
    /// confirmed gone when every workspace has answered again since and the complete listing still lacks it.
    missing: Vec<(String, Vec<u64>)>,
    /// Shown sessions that came from a saved layout: the host should list them, though none was seen listed yet. A complete
    /// listing that lacks one is a miss like for a listed session (two rounds), so a deleted session is cleared from its slot.
    expected: Vec<String>,
    /// The tree revision and completeness `reap` last looked at, so it works again only when one moved.
    looked: Option<(u64, bool)>,
}

impl TreeState {
    /// Opens a session: it is the selection from now on and is reported as pinned. One that is not listed is read
    /// for, because the host lists a pinned session.
    pub fn select(&mut self, id: &str) -> Vec<Read> {
        self.selected = Some(id.to_owned());
        if self.offline {
            // What a filter found below stays listed, as it does with a host.
            if let Some(ws) = self.find_session(id).map(|(ws, _)| ws.id.clone()) {
                self.reach.entry(ws).or_default().held.push(id.to_owned());
            }
        }
        self.touch();
        if self.find_session(id).is_some() {
            Vec::new()
        } else {
            self.signal(Signal::Trees)
        }
    }

    /// No session is the selection (the active slot is not a Session slot).
    pub fn clear_selection(&mut self) {
        if self.selected.take().is_some() {
            self.touch();
        }
    }

    /// The sessions the slots show now, as a set: the order does not matter. Only a session added to the set reads the
    /// trees again (so the host pins it); a swap or a smaller set reads nothing.
    pub fn set_shown(&mut self, ids: &[String]) -> Vec<Read> {
        let added = ids.iter().any(|id| !self.shown.ids.contains(id));
        if !added && ids.len() == self.shown.ids.len() {
            return Vec::new();
        }
        self.shown.ids = ids.to_vec();
        self.shown.labels.retain(|(id, _)| ids.contains(id));
        self.shown.missing.retain(|(id, _)| ids.contains(id));
        self.shown.expected.retain(|id| ids.contains(id));
        self.shown.looked = None;
        if added {
            self.signal(Signal::Trees)
        } else {
            Vec::new()
        }
    }

    /// The sessions a saved layout restored: unlike one a draft just started, they existed before, so the host is expected to list
    /// them. A restored session no listing ever shows is reaped by the same two confirming rounds.
    pub fn expect_listed(&mut self, ids: &[String]) {
        for id in ids {
            if !self.shown.expected.contains(id) {
                self.shown.expected.push(id.clone());
            }
        }
        self.shown.looked = None;
    }

    /// The title and workspace name of a session: the listed ones, else the last seen of a shown session whose row a
    /// filter hides.
    pub fn session_label(&self, id: &str) -> Option<(String, String)> {
        match self.find_session(id) {
            Some((ws, row)) => Some((row.title.clone(), ws.name.clone())),
            None => self.shown.labels.iter().find(|(shown, _)| shown == id).map(|(_, label)| label.clone()),
        }
    }

    /// What every tree read pins: the selection and each shown session.
    pub(crate) fn pinned(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.shown.ids.clone();
        if let Some(id) = self.selected.as_ref().filter(|id| !ids.contains(id)) {
            ids.push(id.clone());
        }
        ids
    }

    /// The pins of one workspace's read: what is listed below "Show more", oldest first, then the slots and the
    /// selection, so that the host's limit, which keeps the end, drops the oldest listed ones first.
    pub(crate) fn pinned_with(&self, held: &[String]) -> Vec<String> {
        let shown = self.pinned();
        held.iter().rev().filter(|id| !shown.contains(id)).cloned().chain(shown.iter().cloned()).collect()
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
    /// just started is not listed yet), and only when two complete listings in a row lack it, never because of a filter,
    /// an unread workspace or one answer that came out of order. It looks again only when the tree or its completeness
    /// moved, and remembers the label of every shown session it finds. A first miss starts one more round (the reads
    /// come back with the answer), so a deletion is confirmed without waiting for another signal from the host.
    pub fn reap(&mut self) -> (Vec<String>, Vec<Read>) {
        let complete = self.listing_is_complete();
        if self.shown.looked == Some((self.rev, complete)) {
            return (Vec::new(), Vec::new());
        }
        self.shown.looked = Some((self.rev, complete));
        let answers: Vec<u64> = self.workspaces.iter().map(|ws| ws.seq).collect();
        let (mut gone, mut confirm) = (Vec::new(), false);
        for id in self.shown.ids.clone() {
            if let Some((ws, row)) = self.find_session(&id) {
                let label = (row.title.clone(), ws.name.clone());
                self.shown.missing.retain(|(missed, _)| *missed != id);
                match self.shown.labels.iter_mut().find(|(shown, _)| *shown == id) {
                    Some((_, known)) => *known = label,
                    None => self.shown.labels.push((id, label)),
                }
            } else if complete && (self.shown.labels.iter().any(|(shown, _)| *shown == id) || self.shown.expected.contains(&id)) {
                match self.shown.missing.iter().find(|(missed, _)| *missed == id) {
                    Some((_, then)) if then.len() == answers.len() && then.iter().zip(&answers).all(|(a, b)| b > a) => gone.push(id),
                    Some(_) => {}
                    None => {
                        self.shown.missing.push((id, answers.clone()));
                        confirm = true;
                    }
                }
            }
        }
        self.shown.labels.retain(|(id, _)| !gone.contains(id));
        self.shown.missing.retain(|(id, _)| !gone.contains(id));
        self.shown.expected.retain(|id| !gone.contains(id));
        let reads = if confirm { self.signal(Signal::Trees) } else { Vec::new() };
        (gone, reads)
    }
}

#[cfg(test)]
#[path = "session_tree_shown_tests.rs"]
mod tests;
