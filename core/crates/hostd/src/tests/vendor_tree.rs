//! The rows and the pages of the session tree, by the cases of the Go host's `session_tree_test.go`,
//! but for the order, the branch rows and the closed fold (FUG-685, FUG-690).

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

/// `count` sessions created one a second, `s00` the oldest; all closed but those in `open`.
fn history(count: usize, open: &[usize]) -> Vec<View> {
    (0..count)
        .map(|n| {
            let state = if open.contains(&n) { "ready" } else { "closed" };
            let mut view = view(&format!("s{n:02}"), state, "2026-12-01T00:00:00Z");
            view.created_at = format!("2026-11-01T00:00:{n:02}Z");
            view
        })
        .collect()
}

/// The ids `s{newest}` down to `s{oldest}`.
fn down(newest: usize, oldest: usize) -> Vec<String> {
    (oldest..=newest).rev().map(|n| format!("s{n:02}")).collect()
}

#[test]
fn closed_sessions_keep_their_place_and_the_older_ones_wait_behind_show_more() {
    let request = pb::ListSessionTreeRequest::default();
    let tree = built(&history(50, &[45]), &[], &request);
    assert_eq!(open_ids(&tree), down(49, 30), "a page, open and closed together");
    assert_eq!(tree.remaining, 30);
    let more = pb::ListSessionTreeRequest { shown_rows: 40, ..Default::default() };
    let longer = built(&history(50, &[45]), &[], &more);
    assert_eq!(open_ids(&longer)[..20], open_ids(&tree)[..], "more rows come at the end only");
    assert_eq!((open_ids(&longer), longer.remaining), (down(49, 10).iter().map(String::as_str).collect(), 10));
    let all = pb::ListSessionTreeRequest { shown_rows: u32::MAX, ..Default::default() };
    assert_eq!(built(&history(50, &[]), &[], &all).remaining, 0);
    let few = built(&history(3, &[]), &[], &request);
    assert_eq!((open_ids(&few), few.remaining), (vec!["s02", "s01", "s00"], 0));
    assert!(built(&[], &[], &request).shown_floor.is_empty());
}

#[test]
fn a_session_that_is_not_closed_or_is_pinned_is_never_behind_show_more() {
    let tree = built(&history(50, &[7]), &[], &pb::ListSessionTreeRequest::default());
    assert_eq!((open_ids(&tree), tree.remaining), (down(49, 7).iter().map(String::as_str).collect(), 7));
    let pinned = pb::ListSessionTreeRequest { pinned_session_ids: vec!["s03".to_owned()], ..Default::default() };
    let tree = built(&history(50, &[]), &[], &pinned);
    assert_eq!((open_ids(&tree).last(), tree.remaining), (Some(&"s03"), 3));
}

#[test]
fn what_was_shown_stays_shown() {
    let first = built(&history(50, &[7]), &[], &pb::ListSessionTreeRequest::default());
    let again = pb::ListSessionTreeRequest { shown_floor: first.shown_floor.clone(), ..Default::default() };
    // The oldest open one closes: its row stays where it was.
    let tree = built(&history(50, &[]), &[], &again);
    assert_eq!(open_ids(&tree), down(49, 7));
    assert_eq!(tree.shown_floor, first.shown_floor);
    // Newer sessions do not push the oldest shown rows out.
    let tree = built(&history(55, &[]), &[], &again);
    assert_eq!(open_ids(&tree).last(), Some(&"s07"));
    // A deleted session at the floor leaves the floor where it was.
    let without: Vec<View> = history(50, &[]).into_iter().filter(|view| view.session_id != "s07").collect();
    let tree = built(&without, &[], &again);
    assert_eq!(open_ids(&tree).last(), Some(&"s08"));
    assert_eq!(tree.shown_floor, first.shown_floor);
}

#[test]
fn a_filter_searches_every_session_and_gives_no_floor() {
    let mut views = history(50, &[]);
    views[2].title = "Old work".to_owned();
    views[1].branch = "feat".to_owned();
    for (query, found) in [(" OLD ", 1), ("feat", 1), ("claude", 50), ("closed", 50), ("ready", 0), ("failed", 0), ("nothing", 0), ("", 50)]
    {
        let request = pb::ListSessionTreeRequest { query: query.to_owned(), filtering: true, ..Default::default() };
        let tree = built(&views, &[], &request);
        assert_eq!((tree.open.len(), tree.remaining, tree.shown_floor.as_str()), (found, 0, ""), "{query}");
    }
}

#[test]
fn a_session_that_failed_is_never_behind_show_more_and_one_that_cannot_resume_is() {
    let request = pb::ListSessionTreeRequest::default();
    for (reason, last) in [("vendor_exit", "s03"), ("actor_failure", "s03"), ("user_request", "s30")] {
        let mut views = history(50, &[]);
        views[3].close_reason = reason.to_owned();
        views[3].updated_at = "2026-12-25T12:00:00Z".to_owned();
        assert_eq!(open_ids(&built(&views, &[], &request)).last(), Some(&last), "{reason}");
    }
    let mut views = history(50, &[]);
    views[3].resumable = false;
    views[3].resume_block = "vendor.not_installed";
    views[3].updated_at = "2026-12-25T12:00:00Z".to_owned();
    assert_eq!(open_ids(&built(&views, &[], &request)).last(), Some(&"s30"));
}

#[test]
fn a_failure_holds_the_list_for_seven_days_and_what_was_shown_stays() {
    let request = pb::ListSessionTreeRequest::default();
    let mut views = history(50, &[]);
    views[3].close_reason = "vendor_exit".to_owned();
    // The clock of these tests stands at 2026-12-26T12:00:00Z.
    for (closed_at, last) in [("2026-12-19T12:00:00Z", "s03"), ("2026-12-19T11:59:59Z", "s30"), ("", "s30")] {
        views[3].updated_at = closed_at.to_owned();
        assert_eq!(open_ids(&built(&views, &[], &request)).last(), Some(&last), "{closed_at:?}");
    }
    views[3].updated_at = "2026-12-19T12:00:00Z".to_owned();
    let shown_floor = built(&views, &[], &request).shown_floor;
    views[3].updated_at = "2026-12-19T11:59:59Z".to_owned();
    let later = pb::ListSessionTreeRequest { shown_floor, ..Default::default() };
    assert_eq!(open_ids(&built(&views, &[], &later)).last(), Some(&"s03"));
}

#[test]
fn a_closed_row_keeps_its_title_and_says_how_it_closed_and_the_filter_finds_it_so() {
    use pb::SessionRowState as State;
    let mut quiet = view("quiet", "closed", "2026-12-26T09:00:00Z");
    quiet.title = "Old work".to_owned();
    let mut failed = view("failed", "closed", "2026-12-26T08:00:00Z");
    failed.close_reason = "vendor_exit".to_owned();
    let views = [quiet, failed, view("open", "ready", "2026-12-26T07:00:00Z")];
    let tree = built(&views, &[], &pb::ListSessionTreeRequest::default());
    let said = |node: &pb::SessionTreeNode| {
        let row = &node.session;
        (row.title.clone(), row.status_line.clone(), row.row_state.as_known().unwrap(), row.closed, row.closed_by_error)
    };
    let expected = [
        ("Old work", "closed \u{b7} 3h", State::SESSION_ROW_STATE_CLOSED, true, false),
        ("Claude \u{b7} repo", "closed \u{b7} 4h", State::SESSION_ROW_STATE_FAILED, true, true),
    ];
    let expected = expected.map(|(title, line, state, closed, by_error)| (title.to_owned(), line.to_owned(), state, closed, by_error));
    assert_eq!(tree.open.iter().take(2).map(said).collect::<Vec<_>>(), expected);
    for (query, found) in [("CLOSED", vec!["quiet", "failed"]), ("failed", vec!["failed"]), ("ready", vec!["open"])] {
        let request = pb::ListSessionTreeRequest { query: query.to_owned(), filtering: true, ..Default::default() };
        assert_eq!(open_ids(&built(&views, &[], &request)), found, "{query}");
    }
}
