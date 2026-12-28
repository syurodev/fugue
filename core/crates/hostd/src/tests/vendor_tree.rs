//! The rows and the fold of the session tree, by the cases of the Go host's `session_tree_test.go`,
//! but for the order and the branch rows (FUG-685).

use std::collections::HashMap;

use fugue_proto::generated::fugue::vendors::v1 as pb;

use super::super::build;
use super::*;

fn now() -> jiff::Timestamp {
    "2026-12-26T12:00:00Z".parse().unwrap()
}

fn view(id: &str, state: &str, updated_at: &str) -> View {
    View {
        session_id: id.to_owned(),
        vendor: "claude".to_owned(),
        state: state.to_owned(),
        created_at: updated_at.to_owned(),
        updated_at: updated_at.to_owned(),
        root_name: "repo".to_owned(),
        resumable: true,
        ..View::default()
    }
}

fn lines(views: Vec<View>, pending: &[(&str, u32)]) -> Vec<(String, String, pb::SessionRowState)> {
    let pending: HashMap<String, u32> = pending.iter().map(|(id, n)| ((*id).to_owned(), *n)).collect();
    rows(views, &pending, now())
        .into_iter()
        .map(|row| (row.wire.session_id, row.wire.status_line, row.wire.row_state.as_known().unwrap()))
        .collect()
}

#[test]
fn a_row_says_what_the_session_needs_newest_created_first() {
    use pb::SessionRowState as State;
    let mut waiting = view("w", "waiting", "2026-12-26T11:00:00Z");
    waiting.waiting_reason = "vault_locked".to_owned();
    let mut failed = view("f", "closed", "2026-12-23T12:00:00Z");
    failed.close_reason = "vendor_exit".to_owned();
    let mut background = view("b", "ready", "2026-12-26T11:59:30Z");
    background.background_agents = 2;
    let views = vec![
        view("q", "closed", "2026-12-26T09:00:00Z"),
        view("untimed", "ready", ""),
        view("asks", "running", "2026-12-26T11:55:00.5Z"),
        waiting,
        failed,
        background,
        view("d", "detached", "2026-12-26T10:00:00Z"),
        view("ahead", "ready", "2026-12-27T00:00:00Z"),
    ];
    let said = lines(views, &[("asks", 2)]);
    let expected = [
        ("ahead", "ready \u{b7} now", State::SESSION_ROW_STATE_READY),
        ("b", "running \u{b7} 2 in background", State::SESSION_ROW_STATE_RUNNING),
        ("asks", "needs you \u{b7} 2 requests", State::SESSION_ROW_STATE_NEEDS_APPROVAL),
        ("w", "waiting \u{b7} vault locked", State::SESSION_ROW_STATE_WAITING),
        ("d", "ready \u{b7} detached", State::SESSION_ROW_STATE_READY),
        ("q", "closed \u{b7} 3h", State::SESSION_ROW_STATE_CLOSED),
        ("f", "closed \u{b7} 3d", State::SESSION_ROW_STATE_FAILED),
        ("untimed", "ready", State::SESSION_ROW_STATE_READY),
    ];
    let expected = expected.map(|(id, line, state)| (id.to_owned(), line.to_owned(), state));
    assert_eq!(said, expected);
}

fn keys(nodes: &[pb::SessionTreeNode]) -> Vec<(String, u32)> {
    let below = |node: &pb::SessionTreeNode| std::iter::once((node.key.clone(), node.level)).chain(keys(&node.children));
    nodes.iter().flat_map(below).collect()
}

fn built(views: &[View], pending: &[(&str, u32)], request: &pb::ListSessionTreeRequest) -> build::Tree {
    let pending: HashMap<String, u32> = pending.iter().map(|(id, n)| ((*id).to_owned(), *n)).collect();
    build::tree(rows(views.to_vec(), &pending, now()), request)
}

fn open_ids(tree: &build::Tree) -> Vec<&str> {
    tree.open.iter().map(|node| node.session.session_id.as_str()).collect()
}

#[test]
fn a_session_keeps_its_place_by_creation_whatever_it_does() {
    let created = |id: &str, at: &str| {
        let mut view = view(id, "ready", at);
        view.created_at = at.to_owned();
        view
    };
    let mut views = vec![
        created("old", "2026-12-01T10:00:00Z"),
        // Half a second later: as text this time would sort before the one without a fraction.
        created("half", "2026-12-20T10:00:00.5Z"),
        created("whole", "2026-12-20T10:00:00Z"),
        created("tie-a", "2026-12-10T10:00:00Z"),
        created("tie-b", "2026-12-10T10:00:00Z"),
        created("untimed", ""),
    ];
    let order = ["half", "whole", "tie-b", "tie-a", "old", "untimed"];
    let request = pb::ListSessionTreeRequest::default();
    assert_eq!(open_ids(&built(&views, &[], &request)), order);
    // The oldest one works, waits for the user, is renamed and was active just now.
    views[0].state = "running".to_owned();
    views[0].title = "Renamed".to_owned();
    views[0].updated_at = "2026-12-26T12:00:00Z".to_owned();
    views.reverse();
    assert_eq!(open_ids(&built(&views, &[("old", 1)], &request)), order);
}

#[test]
fn sessions_stand_directly_under_the_workspace_with_no_branch_row() {
    let mut linked = view("linked", "ready", "2026-12-26T11:00:00Z");
    linked.branch = "feat".to_owned();
    linked.worktree_path = "/trees/feat-1/".to_owned();
    let mut main = view("main", "ready", "2026-12-26T10:00:00Z");
    main.branch = "main".to_owned();
    let mut second = view("second", "ready", "2026-12-26T09:00:00Z");
    second.branch = "feat".to_owned();
    second.worktree_path = "/trees/feat-1/".to_owned();
    let views = [second, view("plain", "ready", "2026-12-26T10:30:00Z"), main, linked];
    let tree = built(&views, &[], &pb::ListSessionTreeRequest::default());
    let order = [("s:linked", 1), ("s:plain", 1), ("s:main", 1), ("s:second", 1)];
    assert_eq!(keys(&tree.open), order.map(|(key, level)| (key.to_owned(), level)));
    assert!(tree.open.iter().all(|node| node.kind.as_known() == Some(pb::SessionTreeNodeKind::SESSION_TREE_NODE_KIND_SESSION)));
    // The row still says where it runs.
    assert_eq!((tree.open[0].session.branch.as_str(), tree.open[0].session.worktree_path.as_str()), ("feat", "/trees/feat-1/"));
}

#[test]
fn closed_sessions_fold_and_page_in_the_order_of_their_creation() {
    // Created in the order of their number, last active in the other order.
    let mut views: Vec<View> = (0..12)
        .map(|n| {
            let mut view = view(&format!("c{n}"), "closed", &format!("2026-12-01T00:00:{:02}Z", 59 - n));
            view.created_at = format!("2026-11-01T00:00:{n:02}Z");
            view
        })
        .collect();
    let mut branch = view("on-branch", "ready", "2026-12-26T11:00:00Z");
    branch.branch = "feat".to_owned();
    let mut pinned = view("pinned", "closed", "2026-12-02T00:00:00Z");
    pinned.title = "Old work".to_owned();
    let mut failed = view("failed", "closed", "2026-12-03T00:00:00Z");
    failed.close_reason = "actor_failure".to_owned();
    views.extend([branch, pinned, failed, view("plain", "ready", "2026-12-26T12:00:00Z")]);
    let mut request = pb::ListSessionTreeRequest { pinned_session_ids: vec!["pinned".to_owned()], ..Default::default() };

    let tree = built(&views, &[], &request);
    assert_eq!(open_ids(&tree), ["plain", "on-branch", "failed", "pinned"]);
    assert_eq!((tree.closed.len(), tree.closed_count, tree.closed_remaining), (0, 12, 0));

    // Seen, the failed one folds too; a page holds ten.
    request.seen_session_ids = vec!["failed".to_owned()];
    request.closed_expanded = true;
    let folded = |tree: &build::Tree| tree.closed.iter().map(|row| row.session_id.clone()).collect::<Vec<_>>();
    let mut order = vec!["failed".to_owned()];
    order.extend((0..12).rev().map(|n| format!("c{n}")));
    let tree = built(&views, &[], &request);
    assert_eq!((tree.closed_count, tree.closed_remaining), (13, 3));
    assert_eq!(folded(&tree), order[..10]);
    request.closed_pages = u32::MAX;
    let tree = built(&views, &[], &request);
    assert_eq!(tree.closed_remaining, 0);
    assert_eq!(folded(&tree), order);

    // A filter matches the title, the branch and the state word, without regard to case.
    for (query, found) in [(" OLD ", 1), ("feat", 1), ("ready", 16), ("claude", 16), ("nothing", 0)] {
        let request = pb::ListSessionTreeRequest { query: query.to_owned(), filtering: true, ..Default::default() };
        let tree = built(&views, &[], &request);
        assert_eq!((tree.open.len(), tree.closed_count), (found, 0), "{query}");
    }
}
