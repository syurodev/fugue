//! Which workspaces just saw a turn end, told from the session tree: it is read for every workspace,
//! also for sessions no slot shows.
//!
//! Purpose: what is measured against the start of a turn (the changed lines of an open file) is read
//! again when one ends.
//! Owner: the store layer. Callers: `store_apply.rs`; `fugue-app` hears the event.

use std::collections::{HashMap, HashSet};

use fugue_hostlink::{SessionTree, TreeNode};
use gpui::EventEmitter;

use crate::store::SessionStore;

/// A turn of a session of this workspace is over.
pub struct TurnsEnded {
    pub workspace_id: String,
}

impl EventEmitter<TurnsEnded> for SessionStore {}

#[derive(Default)]
pub(crate) struct TurnWatch {
    /// The sessions at work in each workspace, as last read.
    at_work: HashMap<String, HashSet<String>>,
}

fn collect(nodes: &[TreeNode], into: &mut HashSet<String>) {
    for node in nodes {
        let session = node.session.as_ref().filter(|session| session.state.at_work());
        into.extend(session.map(|session| session.session_id.clone()));
        collect(&node.children, into);
    }
}

impl TurnWatch {
    /// Takes in a tree the host answered. True when a session that was at work no longer is. One the
    /// list no longer holds counts too: the cost is one read of a file.
    ///
    /// A `filtered` list leaves out sessions at work, so nothing is told from it and every answer counts: the
    /// host answers again when a turn ends. What was last known is kept for when the filter is gone.
    pub(crate) fn answered(&mut self, workspace_id: &str, tree: &SessionTree, filtered: bool) -> bool {
        if filtered {
            return true;
        }
        let mut now = HashSet::new();
        collect(&tree.open, &mut now);
        let ended = self.at_work.get(workspace_id).is_some_and(|before| !before.is_subset(&now));
        self.at_work.insert(workspace_id.to_owned(), now);
        ended
    }
}

#[cfg(test)]
#[path = "turn_watch_tests.rs"]
mod tests;
