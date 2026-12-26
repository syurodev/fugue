//! The rows, the fold and the branches of the session tree, by the cases of the Go host's
//! `session_tree_test.go`.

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
fn a_row_says_what_the_session_needs_newest_first() {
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

#[test]
fn closed_sessions_fold_and_page_and_branches_group() {
    let mut views: Vec<View> = (0..12).map(|n| view(&format!("c{n}"), "closed", &format!("2026-12-01T00:00:{:02}Z", 59 - n))).collect();
    let mut branch = view("on-branch", "ready", "2026-12-26T11:00:00Z");
    branch.branch = "feat".to_owned();
    branch.worktree_path = "/trees/feat-1/".to_owned();
    let mut pinned = view("pinned", "closed", "2026-12-02T00:00:00Z");
    pinned.title = "Old work".to_owned();
    let mut failed = view("failed", "closed", "2026-12-03T00:00:00Z");
    failed.close_reason = "actor_failure".to_owned();
    views.extend([branch, pinned, failed, view("plain", "ready", "2026-12-26T12:00:00Z")]);
    let rows_of = |views: Vec<View>| rows(views, &HashMap::new(), now());
    let mut request = pb::ListSessionTreeRequest { pinned_session_ids: vec!["pinned".to_owned()], ..Default::default() };

    let tree = build::tree(rows_of(views.clone()), &request);
    let open = [("b:feat@/trees/feat-1/", 1), ("s:on-branch", 2), ("s:plain", 1), ("s:failed", 1), ("s:pinned", 1)];
    assert_eq!(keys(&tree.open), open.map(|(key, level)| (key.to_owned(), level)));
    assert_eq!(tree.open[0].worktree_folder, "feat-1");
    assert_eq!(tree.open[0].session_count, 1);
    assert_eq!((tree.closed.len(), tree.closed_count, tree.closed_remaining), (0, 12, 0));

    // Seen, the failed one folds too; a page holds ten.
    request.seen_session_ids = vec!["failed".to_owned()];
    request.closed_expanded = true;
    let tree = build::tree(rows_of(views.clone()), &request);
    assert_eq!((tree.closed.len(), tree.closed_count, tree.closed_remaining), (10, 13, 3));
    request.closed_pages = u32::MAX;
    let tree = build::tree(rows_of(views.clone()), &request);
    assert_eq!((tree.closed.len(), tree.closed_remaining), (13, 0));

    // A filter matches the title, the branch and the state word, without regard to case.
    for (query, found) in [(" OLD ", 1), ("feat", 1), ("ready", 16), ("claude", 16), ("nothing", 0)] {
        let request = pb::ListSessionTreeRequest { query: query.to_owned(), filtering: true, ..Default::default() };
        let tree = build::tree(rows_of(views.clone()), &request);
        let leaves = keys(&tree.open).into_iter().filter(|(key, _)| key.starts_with("s:")).count();
        assert_eq!((leaves, tree.closed_count), (found, 0), "{query}");
    }
}
