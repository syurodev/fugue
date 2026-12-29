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
        ("ahead", "now", State::SESSION_ROW_STATE_READY),
        ("b", "running \u{b7} 2 in background", State::SESSION_ROW_STATE_RUNNING),
        ("asks", "needs you \u{b7} 2 requests", State::SESSION_ROW_STATE_NEEDS_APPROVAL),
        ("w", "waiting \u{b7} vault locked", State::SESSION_ROW_STATE_WAITING),
        // Idle, whatever it is called: only the age, and nothing of being detached or closed.
        ("d", "2h", State::SESSION_ROW_STATE_READY),
        ("q", "3h", State::SESSION_ROW_STATE_CLOSED),
        ("f", "failed \u{b7} 3d", State::SESSION_ROW_STATE_FAILED),
        ("untimed", "", State::SESSION_ROW_STATE_READY),
    ];
    let expected = expected.map(|(id, line, state)| (id.to_owned(), line.to_owned(), state));
    assert_eq!(said, expected);
}

#[test]
fn a_ready_session_whose_vendor_runs_a_turn_of_its_own_is_running() {
    let mut own = view("o", "ready", "2026-12-26T11:59:30Z");
    own.own_turn = true;
    let said = lines(vec![own], &[]);
    assert_eq!(said, [("o".to_owned(), "running".to_owned(), pb::SessionRowState::SESSION_ROW_STATE_RUNNING)]);
}

fn keys(nodes: &[pb::SessionTreeNode]) -> Vec<(String, u32)> {
    let below = |node: &pb::SessionTreeNode| std::iter::once((node.key.clone(), node.level)).chain(keys(&node.children));
    nodes.iter().flat_map(below).collect()
}

fn built(views: &[View], pending: &[(&str, u32)], request: &pb::ListSessionTreeRequest) -> build::Tree {
    let pending: HashMap<String, u32> = pending.iter().map(|(id, n)| ((*id).to_owned(), *n)).collect();
    build::tree(rows(views.to_vec(), &pending, now()), request, now())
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

/// `count` sessions created one a second, `s00` the oldest; all closed but those in `busy`.
fn history(count: usize, busy: &[usize]) -> Vec<View> {
    (0..count)
        .map(|n| {
            let state = if busy.contains(&n) { "running" } else { "closed" };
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

fn ids(ids: &[String]) -> Vec<&str> {
    ids.iter().map(String::as_str).collect()
}

/// The newest ten of fifty, and then `below`.
fn top_and<'a>(top: &'a [String], below: &[&'a str]) -> Vec<&'a str> {
    ids(top).into_iter().chain(below.iter().copied()).collect()
}

fn pinning(pinned: &[&str]) -> pb::ListSessionTreeRequest {
    pb::ListSessionTreeRequest { pinned_session_ids: pinned.iter().map(|id| (*id).to_owned()).collect(), ..Default::default() }
}

#[test]
fn a_list_is_ten_sessions_and_show_more_counts_the_rest() {
    let request = pb::ListSessionTreeRequest::default();
    let top = down(49, 40);
    let tree = built(&history(50, &[45]), &[], &request);
    assert_eq!((open_ids(&tree), tree.rows_above, tree.remaining), (ids(&top), 10, 40));
    let few = built(&history(3, &[]), &[], &request);
    assert_eq!((open_ids(&few), few.rows_above, few.remaining), (vec!["s02", "s01", "s00"], 3, 0));
    let none = built(&[], &[], &request);
    assert!(none.shown_floor.is_empty() && none.rows_above == 0);
}

#[test]
fn an_old_session_that_is_not_idle_stands_below_and_does_not_open_the_list_down_to_it() {
    let top = down(49, 40);
    // Running, and waiting for the user by a request: both listed below, the closed ones between them counted.
    let tree = built(&history(50, &[7]), &[("s03", 1)], &pb::ListSessionTreeRequest::default());
    assert_eq!((open_ids(&tree), tree.rows_above, tree.remaining), (top_and(&top, &["s07", "s03"]), 10, 38));
    for (state, held) in
        [("running", true), ("starting", true), ("waiting", true), ("ready", false), ("detached", false), ("closed", false)]
    {
        let mut views = history(50, &[]);
        state.clone_into(&mut views[7].state);
        let tree = built(&views, &[], &pb::ListSessionTreeRequest::default());
        assert_eq!(open_ids(&tree).contains(&"s07"), held, "{state}");
        assert_eq!(tree.remaining, if held { 39 } else { 40 }, "{state}");
    }
    let mut views = history(50, &[]);
    "ready".clone_into(&mut views[7].state);
    views[7].background_agents = 1;
    assert_eq!(open_ids(&built(&views, &[], &pb::ListSessionTreeRequest::default())).last(), Some(&"s07"), "subagents still work");
}

#[test]
fn a_pinned_session_stands_below_however_old_and_stays_when_it_closes() {
    let top = down(49, 40);
    let tree = built(&history(50, &[]), &[], &pinning(&["s03", "s45", "gone"]));
    assert_eq!((open_ids(&tree), tree.remaining), (top_and(&top, &["s03"]), 39));
    // It was running, the client listed it and pins it: closing moves nothing.
    let open = built(&history(50, &[7]), &[], &pb::ListSessionTreeRequest::default());
    let again = pb::ListSessionTreeRequest { shown_floor: open.shown_floor.clone(), ..pinning(&["s07"]) };
    let closed = built(&history(50, &[]), &[], &again);
    assert_eq!(open_ids(&closed), open_ids(&open));
    assert_eq!(closed.shown_floor, open.shown_floor);
}

#[test]
fn show_more_takes_the_next_ten_above_itself_until_nothing_is_hidden() {
    let views = history(34, &[20, 3]);
    let mut request = pb::ListSessionTreeRequest::default();
    let mut said = Vec::new();
    // Bounded, so that a count that never reaches zero fails and does not hang.
    for _ in 0..8 {
        let tree = built(&views, &[], &request);
        said.push((tree.rows_above, tree.open.len(), tree.remaining));
        if tree.remaining == 0 {
            break;
        }
        request.shown_rows = 10;
        request.shown_floor = tree.shown_floor;
    }
    // s20 and s03 are listed below already, so they are not among the ten of a press: every press
    // shows ten that were not there, and the count falls by ten.
    assert_eq!(said, [(10, 12, 22), (21, 22, 12), (32, 32, 2), (34, 34, 0)]);
    // A pinned one among the next ten is not counted either.
    let first = built(&views, &[], &pinning(&["s22"]));
    let next = pb::ListSessionTreeRequest { shown_rows: 10, shown_floor: first.shown_floor, ..pinning(&["s22"]) };
    let tree = built(&views, &[], &next);
    assert_eq!((tree.rows_above, first.remaining - tree.remaining), (22, 10));
    let all = pb::ListSessionTreeRequest { shown_rows: u32::MAX, ..Default::default() };
    assert_eq!(built(&views, &[], &all).remaining, 0);
}

#[test]
fn a_new_session_does_not_push_the_tenth_behind_show_more_and_the_floor_is_never_from_below() {
    let request = pb::ListSessionTreeRequest::default();
    let first = built(&history(50, &[7]), &[], &request);
    assert_eq!(open_ids(&first).last(), Some(&"s07"));
    let again = pb::ListSessionTreeRequest { shown_floor: first.shown_floor.clone(), ..pinning(&["s07"]) };
    // The floor is the tenth row's, not that of the old one below, which would open the list down to it.
    let tree = built(&history(50, &[7]), &[], &again);
    assert_eq!((tree.rows_above, tree.shown_floor == first.shown_floor), (10, true));
    let tree = built(&history(53, &[7]), &[], &again);
    assert_eq!((tree.rows_above, open_ids(&tree)[12]), (13, "s40"));
    // A deleted session at the floor: the next older one comes up, and the floor goes with it.
    let without: Vec<View> = history(50, &[]).into_iter().filter(|view| view.session_id != "s40").collect();
    let tree = built(&without, &[], &again);
    assert_eq!((tree.rows_above, open_ids(&tree)[9]), (10, "s39"));
}

#[test]
fn a_filter_searches_every_session_by_what_its_row_says() {
    let mut views = history(50, &[]);
    views[2].title = "Old work".to_owned();
    views[1].branch = "feat".to_owned();
    "running".clone_into(&mut views[4].state);
    "detached".clone_into(&mut views[5].state);
    views[6].close_reason = "vendor_exit".to_owned();
    let cases =
        [(" OLD ", 1), ("feat", 1), ("claude", 50), ("running", 1), ("failed", 1), ("closed", 0), ("ready", 0), ("detached", 0), ("", 50)];
    for (query, found) in cases {
        let request = pb::ListSessionTreeRequest { query: query.to_owned(), filtering: true, ..Default::default() };
        let tree = built(&views, &[], &request);
        assert_eq!((tree.open.len(), tree.remaining, tree.rows_above, tree.shown_floor.as_str()), (found, 0, 0, ""), "{query}");
    }
    let asked = pb::ListSessionTreeRequest { query: "needs you".to_owned(), filtering: true, ..Default::default() };
    assert_eq!(open_ids(&built(&views, &[("s09", 1)], &asked)), ["s09"]);
}

#[test]
fn a_failure_holds_a_row_below_for_seven_days_and_one_that_cannot_resume_is_not_held() {
    let request = pb::ListSessionTreeRequest::default();
    let top = down(49, 40);
    for (reason, held) in [("vendor_exit", true), ("actor_failure", true), ("user_request", false)] {
        let mut views = history(50, &[]);
        views[3].close_reason = reason.to_owned();
        views[3].updated_at = "2026-12-25T12:00:00Z".to_owned();
        let below: &[&str] = if held { &["s03"] } else { &[] };
        assert_eq!(open_ids(&built(&views, &[], &request)), top_and(&top, below), "{reason}");
    }
    let mut views = history(50, &[]);
    views[3].close_reason = "vendor_exit".to_owned();
    // The clock of these tests stands at 2026-12-26T12:00:00Z.
    for (closed_at, held) in [("2026-12-19T12:00:00Z", true), ("2026-12-19T11:59:59Z", false), ("", false)] {
        views[3].updated_at = closed_at.to_owned();
        assert_eq!(open_ids(&built(&views, &[], &request)).contains(&"s03"), held, "{closed_at:?}");
    }
    let mut views = history(50, &[]);
    views[3].resumable = false;
    views[3].resume_block = "vendor.not_installed";
    views[3].updated_at = "2026-12-25T12:00:00Z".to_owned();
    assert_eq!(open_ids(&built(&views, &[], &request)), ids(&top));
}

#[test]
fn a_closed_row_keeps_its_title_and_says_only_a_failure() {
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
        ("Old work", "3h", State::SESSION_ROW_STATE_CLOSED, true, false),
        ("Claude \u{b7} repo", "failed \u{b7} 4h", State::SESSION_ROW_STATE_FAILED, true, true),
    ];
    let expected = expected.map(|(title, line, state, closed, by_error)| (title.to_owned(), line.to_owned(), state, closed, by_error));
    assert_eq!(tree.open.iter().take(2).map(said).collect::<Vec<_>>(), expected);
    for (query, found) in [("CLOSED", vec![]), ("failed", vec!["failed"]), ("ready", vec![])] {
        let request = pb::ListSessionTreeRequest { query: query.to_owned(), filtering: true, ..Default::default() };
        assert_eq!(open_ids(&built(&views, &[], &request)), found, "{query}");
    }
}

#[path = "vendor_tree_order.rs"]
mod order;
