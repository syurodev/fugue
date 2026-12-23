//! What the tree has been told: whether the workspaces are known, so an empty tree can be told apart from one still
//! waited for (FUG-574), and where a listed session is.

use crate::session_tree_model::{Read, Signal, TreeState, WorkspaceTree};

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

    /// The demo's stand-in for a list the host has not answered yet.
    pub(crate) fn set_listed(&mut self, listed: bool) {
        self.listed = listed;
        self.touch();
    }

    /// Where a session is, and its row, if the sidebar holds it.
    pub fn find_session(&self, session_id: &str) -> Option<(&WorkspaceTree, &fugue_hostlink::TreeRow)> {
        self.workspaces.iter().find_map(|ws| {
            let tree = ws.tree.as_ref()?;
            let in_open = tree.open.iter().find_map(|n| find_in_node(n, session_id));
            in_open.or_else(|| tree.closed.iter().find(|r| r.session_id == session_id)).map(|row| (ws, row))
        })
    }
}

fn find_in_node<'a>(node: &'a fugue_hostlink::TreeNode, id: &str) -> Option<&'a fugue_hostlink::TreeRow> {
    node.session.as_ref().filter(|s| s.session_id == id).or_else(|| node.children.iter().find_map(|c| find_in_node(c, id)))
}
