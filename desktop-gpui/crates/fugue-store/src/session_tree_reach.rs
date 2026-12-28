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

impl TreeState {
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
            let listed = u32::try_from(tree.open.len()).unwrap_or(u32::MAX);
            self.reach.entry(workspace_id.to_owned()).or_default().rows = listed.saturating_add(PAGE);
        }
        self.touch();
        self.read_workspace(workspace_id, &mut out);
        out
    }
}

#[cfg(test)]
#[path = "session_tree_reach_tests.rs"]
mod tests;
