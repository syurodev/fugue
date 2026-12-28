//! How far down a workspace's list reaches (FUG-690): the newest sessions, then "Show more". The host pages; this
//! keeps what was asked for and reached, so the shown part does not shrink while the app runs, also across a
//! reconnect.

use fugue_hostlink::{SessionTree, TreeNode};

use crate::session_tree_model::{Read, TreeState};

/// How many more sessions one "Show more" asks for: the host's page.
const PAGE: u32 = 20;

#[derive(Clone, Debug, Default)]
pub(crate) struct Reach {
    /// At least this many sessions; zero until "Show more" is pressed.
    pub(crate) rows: u32,
    /// The host's floor of the longest list shown. Floors compare as strings, the older the less.
    pub(crate) floor: String,
}

/// "Show more" from the keyboard: the workspace, and the row that stood before it.
#[derive(Clone, Debug)]
pub(crate) struct Follow {
    pub(crate) workspace_id: String,
    after: String,
}

impl TreeState {
    /// Moves with every cursor move that the view did not ask for itself, so it can scroll to the row.
    pub fn moved(&self) -> u64 {
        self.moved
    }

    /// Remembers where "Show more" of this workspace stands, before it is pressed.
    pub(crate) fn follow_from(&mut self, workspace_id: &str) {
        let rows = self.rows();
        let more = format!("m:{workspace_id}");
        let before = rows.iter().position(|row| row.key == more).and_then(|at| at.checked_sub(1));
        self.follow = before.map(|at| Follow { workspace_id: workspace_id.to_owned(), after: rows[at].key.clone() });
    }

    /// Puts the cursor on the first row "Show more" brought, unless it was moved away meanwhile.
    pub(crate) fn follow_more(&mut self) {
        let Some(follow) = &self.follow else { return };
        if self.cursor.as_deref() != Some(format!("m:{}", follow.workspace_id).as_str()) {
            self.follow = None;
            return;
        }
        let rows = self.rows();
        let after = rows.iter().position(|row| row.key == follow.after);
        let next = after.and_then(|at| rows.get(at + 1)).filter(|row| row.session_id().is_some());
        if let Some(key) = next.map(|row| row.key.clone()) {
            self.follow = None;
            self.cursor = Some(key);
            self.moved += 1;
            self.touch();
        }
    }

    pub(crate) fn reach_of(&self, workspace_id: &str) -> Reach {
        self.reach.get(workspace_id).cloned().unwrap_or_default()
    }

    /// Takes the floor of an answer. False for an answer to a read sent before the list grew: applying it would hide
    /// rows that are shown, so it is read again instead.
    pub(crate) fn reached(&mut self, workspace_id: &str, floor: &str) -> bool {
        if floor.is_empty() {
            return true;
        }
        let reach = self.reach.entry(workspace_id.to_owned()).or_default();
        if !reach.floor.is_empty() && floor > reach.floor.as_str() {
            return false;
        }
        floor.clone_into(&mut reach.floor);
        true
    }

    /// The part of a tree the list shows. The host sends no more than that; the demo holds every session and keeps
    /// its last `remaining` back until a filter or "Show more".
    pub(crate) fn listed_nodes<'a>(&self, tree: &'a SessionTree) -> &'a [TreeNode] {
        let held_back = if self.offline && self.query.is_empty() { tree.remaining as usize } else { 0 };
        &tree.open[..tree.open.len().saturating_sub(held_back)]
    }

    /// "Show more": one more page of older sessions.
    pub fn show_more(&mut self, workspace_id: &str) -> Vec<Read> {
        let mut out = Vec::new();
        let offline = self.offline;
        let Some(tree) = self.workspaces.iter_mut().find(|w| w.id == workspace_id).and_then(|w| w.tree.as_mut()) else { return out };
        if offline {
            tree.remaining = tree.remaining.saturating_sub(PAGE);
        } else {
            // Counted from what is listed, not from what was asked: a second press before the answer asks for the same
            // page, so a double press loads one page.
            let listed = u32::try_from(tree.open.len()).unwrap_or(u32::MAX);
            self.reach.entry(workspace_id.to_owned()).or_default().rows = listed.saturating_add(PAGE);
        }
        self.touch();
        // The demo has the rows at once; with a host they arrive with its answer.
        self.follow_more();
        self.read_workspace(workspace_id, &mut out);
        out
    }
}

#[cfg(test)]
#[path = "session_tree_reach_tests.rs"]
mod tests;
