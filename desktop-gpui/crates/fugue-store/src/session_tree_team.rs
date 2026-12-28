//! A team in the sidebar's tree (FUG-591): the lead's node with its members, whatever is folded. Folding is client
//! state that only hides rows, so a folded team still has its members here.

use fugue_hostlink::{NodeKind, TreeNode};

use crate::session_tree_model::TreeState;

impl TreeState {
    /// The team `session_id` leads, if it is a team lead the sidebar lists.
    pub fn team_of(&self, session_id: &str) -> Option<&TreeNode> {
        self.workspaces().iter().filter_map(|ws| ws.tree.as_ref()).find_map(|tree| lead_in(&tree.open, session_id))
    }
}

fn lead_in<'a>(nodes: &'a [TreeNode], session_id: &str) -> Option<&'a TreeNode> {
    nodes.iter().find_map(|node| {
        let leads = node.kind == NodeKind::Lead && node.session.as_ref().is_some_and(|row| row.session_id == session_id);
        if leads {
            Some(node)
        } else {
            lead_in(&node.children, session_id)
        }
    })
}

#[cfg(test)]
mod tests {
    use crate::session_tree_model::tests::{tree, ws};
    use crate::session_tree_model::TreeState;
    use fugue_hostlink::SessionTree;

    #[test]
    fn a_folded_team_still_has_its_members_and_only_a_lead_has_a_team() {
        let mut state = TreeState::offline(vec![(ws("w", "demo"), SessionTree { remaining: 0, ..tree() })]);
        state.toggle_fold("w/l:lead");
        assert!(state.rows().iter().all(|row| row.session_id() != Some("m1")), "the fold hides the members");
        assert_eq!(state.team_of("lead").map(|team| team.children.len()), Some(2));
        assert!(state.team_of("m1").is_none() && state.team_of("lone").is_none());
    }
}
