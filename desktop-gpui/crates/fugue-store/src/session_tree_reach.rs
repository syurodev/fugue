//! How far a workspace's list reaches (FUG-690, FUG-692): the newest sessions, "Show more", and below it the older
//! ones that are not idle, pinned or failed lately. The host decides; this keeps what was asked for and listed, so
//! that no row leaves or moves while the app runs, also across a reconnect.

use std::collections::HashSet;

use fugue_hostlink::{SessionTree, TreeNode};

use crate::session_tree_model::{Read, TreeState};
use crate::session_tree_rows::RowKind;

/// How many more sessions one "Show more" asks for: the host's page.
const PAGE: u32 = 10;

#[derive(Clone, Debug, Default)]
pub(crate) struct Reach {
    /// At least this many sessions above "Show more"; zero until it is pressed.
    pub(crate) rows: u32,
    /// The host's floor of the longest list shown. Floors compare as strings, the older the less.
    pub(crate) floor: String,
    /// The sessions listed below "Show more", newest created first. Every read pins them.
    pub(crate) held: Vec<String>,
    /// Held sessions an answer lacked, asked for once more.
    asked_again: Vec<String>,
}

/// "Show more" from the keyboard: the workspace, the row that stood before it, and every row there was.
#[derive(Clone, Debug)]
pub(crate) struct Follow {
    pub(crate) workspace_id: String,
    after: String,
    known: HashSet<String>,
}

/// What of a tree is listed: the rows above "Show more", those below it, and how many sessions it hides.
pub(crate) struct Listed<'a> {
    pub(crate) above: Vec<&'a TreeNode>,
    pub(crate) below: Vec<&'a TreeNode>,
    pub(crate) hidden: u32,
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
        self.follow = before.map(|at| Follow {
            workspace_id: workspace_id.to_owned(),
            after: rows[at].key.clone(),
            known: rows.iter().map(|row| row.key.clone()).collect(),
        });
    }

    /// Puts the cursor on the first row "Show more" brought, unless it was moved away meanwhile. With none that
    /// was not listed before (the page was all rows from below), on the first that came above it.
    pub(crate) fn follow_more(&mut self) {
        let Some(follow) = &self.follow else { return };
        if self.cursor.as_deref() != Some(format!("m:{}", follow.workspace_id).as_str()) {
            self.follow = None;
            return;
        }
        let rows = self.rows();
        let Some(from) = rows.iter().position(|row| row.key == follow.after).map(|at| at + 1) else { return };
        let Some(next) = rows.get(from).filter(|row| row.session_id().is_some()) else { return };
        let mut brought = rows[from..].iter().take_while(|row| row.depth > 0 && !matches!(row.kind, RowKind::ShowMore { .. }));
        let new = brought.find(|row| row.session_id().is_some() && !follow.known.contains(&row.key));
        let key = new.unwrap_or(next).key.clone();
        self.follow = None;
        self.cursor = Some(key);
        self.moved += 1;
        self.touch();
    }

    pub(crate) fn reach_of(&self, workspace_id: &str) -> Reach {
        self.reach.get(workspace_id).cloned().unwrap_or_default()
    }

    /// Takes the floor and the rows below of an answer. False for one that would take rows away, which is read
    /// again instead: an answer to a read sent before the list grew, or before a row below was listed. A held row
    /// the next answer lacks as well is gone for good.
    pub(crate) fn reached(&mut self, workspace_id: &str, tree: &SessionTree) -> bool {
        // A filtered answer: neither a floor nor rows below.
        if tree.shown_floor.is_empty() {
            return true;
        }
        let reach = self.reach.entry(workspace_id.to_owned()).or_default();
        if !reach.floor.is_empty() && tree.shown_floor > reach.floor {
            return false;
        }
        let listed: HashSet<&str> = tree.open.iter().filter_map(session_of).collect();
        let lost: Vec<String> = reach.held.iter().filter(|id| !listed.contains(id.as_str())).cloned().collect();
        if lost.iter().any(|id| !reach.asked_again.contains(id)) {
            reach.asked_again = lost;
            return false;
        }
        reach.asked_again.clear();
        reach.floor.clone_from(&tree.shown_floor);
        reach.held = tree.open.iter().skip(tree.rows_above as usize).filter_map(session_of).map(str::to_owned).collect();
        true
    }

    /// The host sends no more than what is listed; the demo holds every session and, in a tree that says it has
    /// `remaining` ones, hides the idle ones past its rows above until a filter or "Show more".
    pub(crate) fn listing<'a>(&self, workspace_id: &str, tree: &'a SessionTree) -> Listed<'a> {
        if self.offline && (!self.query.is_empty() || tree.remaining == 0) {
            return Listed { above: tree.open.iter().collect(), below: Vec::new(), hidden: 0 };
        }
        let (above, rest) = tree.open.split_at((tree.rows_above as usize).min(tree.open.len()));
        let above = above.iter().collect();
        if !self.offline {
            return Listed { above, below: rest.iter().collect(), hidden: tree.remaining };
        }
        let mut pinned = self.pinned();
        pinned.extend(self.reach_of(workspace_id).held);
        let held = |node: &&TreeNode| {
            node.session.as_ref().is_some_and(|row| {
                let state = node.combined.unwrap_or(row.state);
                !state.idle() || row.closed_by_error || pinned.contains(&row.session_id)
            })
        };
        let below: Vec<&TreeNode> = rest.iter().filter(held).collect();
        let hidden = u32::try_from(rest.len() - below.len()).unwrap_or(u32::MAX);
        Listed { above, below, hidden }
    }

    /// "Show more": one more page of older sessions.
    pub fn show_more(&mut self, workspace_id: &str) -> Vec<Read> {
        let mut out = Vec::new();
        let offline = self.offline;
        let Some(tree) = self.workspaces.iter_mut().find(|w| w.id == workspace_id).and_then(|w| w.tree.as_mut()) else { return out };
        // Counted from what stands above, not from what was asked: a second press before the answer asks for the
        // same page, so a double press loads one page.
        let asked = tree.rows_above.saturating_add(PAGE);
        if offline {
            tree.rows_above = asked;
        } else {
            self.reach.entry(workspace_id.to_owned()).or_default().rows = asked;
        }
        self.touch();
        // The demo has the rows at once; with a host they arrive with its answer.
        self.follow_more();
        self.read_workspace(workspace_id, &mut out);
        out
    }
}

fn session_of(node: &TreeNode) -> Option<&str> {
    node.session.as_ref().map(|row| row.session_id.as_str())
}

#[cfg(test)]
#[path = "session_tree_reach_tests.rs"]
mod tests;
