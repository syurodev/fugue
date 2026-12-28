//! What the tree has been told: whether the workspaces are known, so an empty tree can be told apart from one still
//! waited for (FUG-574), where a listed session is, and which one the app opens on.

use crate::session_tree_model::{Read, Signal, TreeState, WorkspaceTree};

/// The longest the app waits for every workspace before it chooses the session to open on among those that answered.
pub(crate) const FIRST_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

impl TreeState {
    /// Whether the workspaces are known (they may be none).
    pub fn listed(&self) -> bool {
        self.listed
    }

    /// The list could not be read and nothing else has answered since.
    pub fn list_failed(&self) -> bool {
        self.list_failed
    }

    /// The Retry of a failed first read.
    pub fn retry_list(&mut self) -> Vec<Read> {
        self.list_failed = false;
        self.touch();
        self.signal(Signal::Workspaces)
    }

    /// The session the app opens on: the first listed one at work (running, needs you, waiting), else the first
    /// one, which is the newest of the first workspace. `None` while a workspace is waited for, until
    /// `stop_waiting`; after it, while none has answered with a session.
    pub fn first_session(&self) -> Option<String> {
        if !self.waited && !self.workspaces.iter().all(|ws| ws.tree.is_some() || ws.stale) {
            return None;
        }
        // The host names it, the same under every view; the demo and an older host are read by their rows.
        let trees = || self.workspaces.iter().filter_map(|ws| ws.tree.as_ref()).filter(|tree| !tree.start_session_id.is_empty());
        if let Some(tree) = trees().find(|tree| tree.start_at_work).or_else(|| trees().next()) {
            return Some(tree.start_session_id.clone());
        }
        let rows = self.rows();
        let mut sessions = rows.iter().filter(|row| row.session_id().is_some());
        let busy = sessions.clone().find(|row| row.kind.at_work());
        busy.or_else(|| sessions.next()).and_then(|row| row.session_id().map(str::to_owned))
    }

    /// `FIRST_WAIT` is over.
    pub(crate) fn stop_waiting(&mut self) {
        self.waited = true;
    }

    /// The demo's stand-in for a list the host has not answered yet.
    pub(crate) fn set_listed(&mut self, listed: bool) {
        self.listed = listed;
        self.touch();
    }

    /// Where a session is, and its row, if the sidebar holds it.
    pub fn find_session(&self, session_id: &str) -> Option<(&WorkspaceTree, &fugue_hostlink::TreeRow)> {
        self.workspaces.iter().find_map(|ws| {
            let tree = ws.tree.as_ref()?;
            tree.open.iter().find_map(|n| find_in_node(n, session_id)).map(|row| (ws, row))
        })
    }
}

fn find_in_node<'a>(node: &'a fugue_hostlink::TreeNode, id: &str) -> Option<&'a fugue_hostlink::TreeRow> {
    node.session.as_ref().filter(|s| s.session_id == id).or_else(|| node.children.iter().find_map(|c| find_in_node(c, id)))
}
