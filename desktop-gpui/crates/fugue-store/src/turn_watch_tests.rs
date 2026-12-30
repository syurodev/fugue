use fugue_hostlink::{NodeKind, PullState, RowState, TreeRow, VendorKind};

use super::*;

fn node(id: &str, state: RowState, children: Vec<TreeNode>) -> TreeNode {
    let row = TreeRow {
        session_id: id.to_owned(),
        title: String::new(),
        vendor: VendorKind::Claude,
        model: String::new(),
        state,
        status_detail: String::new(),
        pending_count: 0,
        closed: false,
        closed_by_error: false,
        status_line: String::new(),
        role_name: String::new(),
        branch: String::new(),
        worktree_folder: String::new(),
        pull_count: 0,
        pull_state: PullState::Unknown,
    };
    TreeNode { key: id.to_owned(), kind: NodeKind::Session, session: Some(row), children, member_count: 0, combined: None }
}

fn tree(lead: RowState, member: RowState) -> SessionTree {
    SessionTree { open: vec![node("lead", lead, vec![node("member", member, Vec::new())])], ..SessionTree::default() }
}

#[test]
fn a_turn_has_ended_when_a_session_is_no_longer_at_work() {
    use RowState::{NeedsApproval, Ready, Running};
    let mut watch = TurnWatch::default();
    assert!(!watch.answered("w", &tree(Ready, Ready)));
    assert!(!watch.answered("w", &tree(Ready, Running)));
    // Asking for approval is the same turn.
    assert!(!watch.answered("w", &tree(Ready, NeedsApproval)));
    // Another workspace has its own sessions.
    assert!(!watch.answered("other", &tree(Ready, Ready)));
    assert!(watch.answered("w", &tree(Running, Ready)));
    assert!(watch.answered("w", &SessionTree::default()));
    assert!(!watch.answered("w", &SessionTree::default()));
}
