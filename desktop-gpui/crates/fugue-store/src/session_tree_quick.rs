//! What Quick Open (FUG-431) lists: every workspace and every session the sidebar's tree holds, flattened, those its
//! text found behind "Show more" (`session_tree_search.rs`), and the one thing Quick Open does to the tree itself,
//! revealing a workspace. Pure: no GPUI, no reads.

use std::collections::HashSet;

use fugue_hostlink::{Recency, RowState, TreeNode};

use crate::session_tree_model::{workspace_key, TreeState};

/// What a Quick Open entry stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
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
    /// The host's second line (the age alone for an idle session); empty for a workspace.
    pub status_line: String,
    /// Sessions the workspace holds, the ones behind "Show more" included, for a workspace entry. `None` for a
    /// session, and under an activity filter, whose list counts only what it lets through.
    pub sessions: Option<usize>,
    /// The host found this session for the text of Quick Open: it is listed even if the palette's matcher, which reads
    /// less of a row, does not know it.
    pub found: bool,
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
                let listed = self.listing(&ws.id, tree);
                for node in listed.above.into_iter().chain(listed.below) {
                    push_node(&mut sessions, &ws.name, node);
                }
                // What is listed, and the ones behind "Show more".
                held = sessions.len() - before + listed.hidden as usize;
            }
            if let Some(found) = self.searched(&ws.id, ws.tree.as_ref()) {
                let mut listed = Vec::new();
                found.open.iter().for_each(|node| push_node(&mut listed, &ws.name, node));
                let known: HashSet<QuickTarget> = sessions.iter().map(|entry| entry.target.clone()).collect();
                sessions.extend(listed.into_iter().filter(|entry| !known.contains(&entry.target)));
            }
            if !ws.id.is_empty() {
                workspaces.push(QuickEntry {
                    target: QuickTarget::Workspace(ws.id.clone()),
                    title: ws.name.clone(),
                    workspace: String::new(),
                    state: None,
                    status_line: String::new(),
                    sessions: (ws.shown.0.recency == Recency::All).then_some(held),
                    found: false,
                });
            }
        }
        let hits = self.search_hits();
        for entry in &mut sessions {
            entry.found = matches!(&entry.target, QuickTarget::Session(id) if hits.contains(id.as_str()));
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
        sessions: None,
        found: false,
    }
}

#[cfg(test)]
#[path = "session_tree_quick_tests.rs"]
mod tests;
