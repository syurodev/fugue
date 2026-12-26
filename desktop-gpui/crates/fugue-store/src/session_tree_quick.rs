//! What Quick Open (FUG-431) lists: every workspace and every session the sidebar's tree holds, flattened, and the
//! one thing Quick Open does to the tree itself, revealing a workspace. Pure: no GPUI, no reads. Only what the tree
//! already holds is listed (a closed session appears once its fold was opened), so Quick Open never asks the host for
//! more than the sidebar does.

use fugue_hostlink::{RowState, TreeNode};

use crate::session_tree_model::{workspace_key, TreeState};

/// What a Quick Open entry stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickTarget {
    Workspace(String),
    Session(String),
}

/// One line of Quick Open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickEntry {
    pub target: QuickTarget,
    /// The session's title, or the workspace's name.
    pub title: String,
    /// The workspace a session belongs to; empty for a workspace entry.
    pub workspace: String,
    /// `None` for a workspace.
    pub state: Option<RowState>,
    /// The host's second line ("ready · 2h"); empty for a workspace.
    pub status_line: String,
    /// Sessions the workspace holds, the folded ones included, for a workspace entry; 0 for a session.
    pub sessions: usize,
}

impl TreeState {
    /// The workspaces first (with how many sessions each holds), then every session in the sidebar's order. A
    /// workspace the host gave no id is left out: it cannot be revealed.
    pub fn quick_entries(&self) -> Vec<QuickEntry> {
        let mut workspaces = Vec::new();
        let mut sessions = Vec::new();
        for ws in self.workspaces() {
            let mut held = 0;
            if let Some(tree) = &ws.tree {
                let before = sessions.len();
                for node in &tree.open {
                    push_node(&mut sessions, &ws.name, node);
                }
                // The host counts every closed session; it lists them only once their fold was opened.
                held = sessions.len() - before + (tree.closed_count as usize).max(tree.closed.len());
                for row in &tree.closed {
                    sessions.push(session_entry(&ws.name, row));
                }
            }
            if !ws.id.is_empty() {
                workspaces.push(QuickEntry {
                    target: QuickTarget::Workspace(ws.id.clone()),
                    title: ws.name.clone(),
                    workspace: String::new(),
                    state: None,
                    status_line: String::new(),
                    sessions: held,
                });
            }
        }
        workspaces.extend(sessions);
        workspaces
    }

    /// Unfolds a workspace in the sidebar and puts the keyboard cursor on its row. Client state only: nothing is
    /// read. Returns false for a workspace the tree does not hold.
    pub fn reveal_workspace(&mut self, workspace_id: &str) -> bool {
        if !self.workspaces().iter().any(|ws| ws.id == workspace_id) {
            return false;
        }
        let key = workspace_key(workspace_id);
        self.collapsed.remove(&key);
        self.cursor = Some(key);
        self.touch();
        true
    }
}

fn push_node(out: &mut Vec<QuickEntry>, workspace: &str, node: &TreeNode) {
    if let Some(row) = &node.session {
        out.push(session_entry(workspace, row));
    }
    for child in &node.children {
        push_node(out, workspace, child);
    }
}

fn session_entry(workspace: &str, row: &fugue_hostlink::TreeRow) -> QuickEntry {
    QuickEntry {
        target: QuickTarget::Session(row.session_id.clone()),
        title: row.title.clone(),
        workspace: workspace.to_owned(),
        state: Some(row.state),
        status_line: row.status_line.clone(),
        sessions: 0,
    }
}

#[cfg(test)]
#[path = "session_tree_quick_tests.rs"]
mod tests;
