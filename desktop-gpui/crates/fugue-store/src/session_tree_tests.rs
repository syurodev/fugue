//! The tree state's transitions as plain tests: coalescing, ordering, selection, folding and the keyboard.

use fugue_hostlink::{NodeKind, RowState, RpcFailure, SessionTree, TreeNode, TreeRow, VendorKind, Workspace};

use std::rc::Rc;

use super::*;
use crate::session_tree_rows::{Nav, RowKind};

pub(crate) fn row(id: &str, state: RowState) -> TreeRow {
    TreeRow {
        session_id: id.into(),
        title: format!("title {id}"),
        vendor: VendorKind::Claude,
        model: "m".into(),
        state,
        status_detail: String::new(),
        pending_count: 0,
        closed: state == RowState::Closed,
        closed_by_error: false,
        status_line: "ready".into(),
        role_name: String::new(),
        branch: String::new(),
        worktree_folder: String::new(),
        pull_count: 0,
        pull_state: Default::default(),
    }
}

pub(crate) fn node(key: &str, kind: NodeKind, session: Option<TreeRow>, children: Vec<TreeNode>) -> TreeNode {
    TreeNode { key: key.into(), kind, session, children, member_count: 0, combined: None }
}

/// A team (a lead and two members), a lone session and two closed ones, with ten older sessions behind "Show more".
pub(crate) fn tree() -> SessionTree {
    let members = vec![
        node("s:m1", NodeKind::Member, Some(row("m1", RowState::Running)), vec![]),
        node("s:m2", NodeKind::Member, Some(row("m2", RowState::Ready)), vec![]),
    ];
    let lead = node("l:lead", NodeKind::Lead, Some(row("lead", RowState::Running)), members);
    let lone = node("s:lone", NodeKind::Session, Some(row("lone", RowState::Ready)), vec![]);
    let closed = |id: &str| node(&format!("s:{id}"), NodeKind::Session, Some(row(id, RowState::Closed)), vec![]);
    SessionTree { open: vec![lead, lone, closed("c1"), closed("c2")], rows_above: 4, remaining: 10, ..Default::default() }
}

pub(crate) fn ws(id: &str, name: &str) -> Workspace {
    Workspace { id: id.into(), name: name.into() }
}

pub(crate) fn failure() -> RpcFailure {
    RpcFailure { code: "unavailable".into() }
}

/// A state that has read two workspaces and their trees.
pub(crate) fn loaded() -> TreeState {
    let mut s = TreeState::default();
    assert_eq!(s.signal(Signal::Workspaces), vec![Read::Workspaces]);
    let reads = s.on_workspaces(1, Ok(vec![ws("w2", "beta"), ws("w1", "Alpha")]));
    assert_eq!(reads.len(), 2);
    s.on_tree(2, "w1", Ok(tree()));
    s.on_tree(3, "w2", Ok(SessionTree::default()));
    s
}

/// The query and filtering flag sent for the workspace of that name.
pub(crate) fn req(s: &TreeState, name: &str) -> (String, bool) {
    let r = s.request(s.workspaces().iter().find(|w| w.name == name).unwrap_or_else(|| panic!("no workspace {name}")));
    (r.query, r.filtering)
}

pub(crate) fn keys(s: &TreeState) -> Vec<String> {
    s.rows().iter().map(|r| r.key.clone()).collect()
}

#[test]
fn signals_coalesce_into_one_round_and_the_next_one_waits_for_the_settle() {
    let mut s = TreeState::default();
    assert_eq!(s.signal(Signal::Workspaces), vec![Read::Workspaces], "nothing is known yet: the list is read first");
    for _ in 0..5 {
        assert!(s.signal(Signal::Trees).is_empty(), "a signal while a read is in flight only marks the state dirty");
    }
    let reads = s.on_workspaces(1, Ok(vec![ws("w1", "a")]));
    assert_eq!(reads.len(), 1, "the round goes on to the trees");
    assert!(!s.take_settle(), "the last read has not answered yet");
    assert!(s.on_tree(2, "w1", Ok(SessionTree::default())).is_empty(), "the next round does not start at once");
    assert!(s.take_settle(), "the store is asked to wait");
    assert!(!s.take_settle(), "once");
    assert!(s.signal(Signal::Trees).is_empty(), "a signal during the wait is folded into the pending round");
    let again = s.settled();
    assert!(matches!(again.as_slice(), [Read::Tree(r)] if r.workspace_id == "w1"), "six signals cost one more round, trees only");
    assert!(s.on_tree(3, "w1", Ok(SessionTree::default())).is_empty());
    assert!(!s.take_settle(), "nothing was signalled since: no wait");
    assert!(matches!(s.signal(Signal::Trees).as_slice(), [Read::Tree(_)]), "idle again: the next signal reads at once");
}

#[test]
fn only_a_workspaces_signal_reads_the_workspace_list_again() {
    let mut s = loaded();
    let trees = s.signal(Signal::Trees);
    assert_eq!(trees.len(), 2);
    assert!(trees.iter().all(|r| matches!(r, Read::Tree(_))), "an activity tick reads the trees only");
    s.on_tree(60, "w1", Ok(tree()));
    s.on_tree(61, "w2", Ok(SessionTree::default()));
    assert_eq!(s.signal(Signal::Workspaces), vec![Read::Workspaces]);
    // A workspaces signal folded into a round keeps its meaning through the settle.
    assert!(s.signal(Signal::Trees).is_empty() && s.signal(Signal::Workspaces).is_empty());
    s.on_workspaces(62, Ok(vec![ws("w1", "Alpha")]));
    s.on_tree(63, "w1", Ok(tree()));
    assert!(s.take_settle());
    assert_eq!(s.settled(), vec![Read::Workspaces]);
}

#[test]
fn an_answer_older_than_the_newest_applied_is_dropped() {
    let mut s = loaded();
    let newer = SessionTree { remaining: 7, ..Default::default() };
    s.show_more("w1");
    s.on_tree(9, "w1", Ok(newer));
    s.on_tree(5, "w1", Ok(tree()));
    assert_eq!(s.workspaces()[0].tree.as_ref().map(|t| t.remaining), Some(7), "seq 5 came after seq 9 and is dropped");
    s.on_tree(9, "w1", Ok(tree()));
    assert_eq!(s.workspaces()[0].tree.as_ref().map(|t| t.remaining), Some(7), "an equal number is not newer");
}

#[test]
fn a_failure_keeps_the_last_tree_and_blocks_older_answers() {
    let mut s = loaded();
    s.on_tree(10, "w1", Err(failure()));
    assert!(s.workspaces()[0].tree.is_some(), "the last tree stays on screen");
    s.on_tree(8, "w1", Ok(SessionTree { remaining: 1, ..Default::default() }));
    assert_eq!(s.workspaces()[0].tree.as_ref().map(|t| t.remaining), Some(10));
    s.on_workspaces(4, Err(failure()));
    assert_eq!(s.workspaces().len(), 2);
}

#[test]
fn workspaces_are_sorted_by_name_and_keep_their_state_across_reads() {
    let mut s = loaded();
    assert_eq!(s.workspaces().iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["Alpha", "beta"]);
    s.show_more("w1");
    s.signal(Signal::Workspaces);
    s.on_workspaces(20, Ok(vec![ws("w1", "Alpha 2")]));
    assert_eq!(s.workspaces().len(), 1, "a workspace the host no longer lists is gone");
    assert_eq!((s.workspaces()[0].name.as_str(), s.reach_of("w1").more), ("Alpha 2", 10));
    assert!(s.workspaces()[0].tree.is_some(), "the tree is kept while the next read is on its way");
}

#[test]
fn a_stale_workspaces_answer_is_dropped_but_still_counts_as_answered() {
    let mut s = TreeState::default();
    s.signal(Signal::Workspaces);
    s.on_workspaces(7, Ok(vec![ws("w1", "a")]));
    s.on_tree(8, "w1", Ok(SessionTree::default()));
    s.signal(Signal::Workspaces);
    let reads = s.on_workspaces(3, Ok(vec![ws("other", "x")]));
    assert!(reads.is_empty());
    assert_eq!(s.workspaces()[0].id, "w1");
    assert_eq!(s.signal(Signal::Workspaces), vec![Read::Workspaces], "nothing is left in flight");
}

#[test]
fn a_new_connection_forgets_what_was_in_flight_and_reads_nothing_itself() {
    let mut s = TreeState::default();
    s.signal(Signal::Workspaces);
    assert!(s.signal(Signal::Trees).is_empty());
    s.reconnected();
    assert!(!s.take_settle());
    assert_eq!(s.signal(Signal::Workspaces), vec![Read::Workspaces], "the first topic snapshot reads at once");
}

#[test]
fn the_selection_is_by_session_id_and_survives_a_read_that_moves_the_session() {
    let mut s = loaded();
    assert!(s.select("m2").is_empty(), "an open session needs no read");
    assert_eq!(s.selected(), Some("m2"));
    // The read now holds the same session as a lone row in another place.
    let moved = SessionTree { open: vec![node("s:m2", NodeKind::Session, Some(row("m2", RowState::Ready)), vec![])], ..Default::default() };
    s.on_tree(30, "w1", Ok(moved));
    assert_eq!(s.selected(), Some("m2"));
    assert!(s.rows().iter().any(|r| r.session_id() == Some("m2")));
    // The session vanishes from the host: the selection stays by id; nothing invents another one.
    s.on_tree(31, "w1", Ok(SessionTree::default()));
    assert_eq!(s.selected(), Some("m2"));
}

#[test]
fn a_selection_that_is_not_listed_is_pinned_and_read_for() {
    let mut s = loaded();
    assert!(s.select("c1").is_empty(), "a listed closed session stays where it is");
    let reads = s.select("older");
    assert_eq!(reads.len(), 2, "its workspace is not known, so every one is read");
    assert!(reads.iter().all(|read| matches!(read, Read::Tree(req) if req.pinned == ["older"])), "{reads:?}");
}

#[test]
fn folding_a_lead_is_client_state_and_hides_the_children() {
    let mut s = loaded();
    let all = keys(&s);
    assert!(all.contains(&"w1/s:m1".to_owned()));
    s.toggle_fold("w1/l:lead");
    assert!(!keys(&s).contains(&"w1/s:m1".to_owned()));
    assert!(keys(&s).contains(&"w1/s:lone".to_owned()));
    // The fold is kept by key, so a read does not unfold it.
    s.on_tree(40, "w1", Ok(tree()));
    assert!(!keys(&s).contains(&"w1/s:m1".to_owned()));
}

#[test]
fn a_filter_is_the_hosts_and_forces_every_row_open() {
    let mut s = loaded();
    s.toggle_fold("w1/l:lead");
    let reads = s.set_query("  lead ");
    assert!(reads.len() == 2 && reads.iter().all(|r| matches!(r, Read::Tree(t) if t.query == "lead" && t.filtering)), "{reads:?}");
    assert_eq!(s.query(), "lead");
    assert!(s.set_query("lead").is_empty(), "an unchanged filter reads nothing");
    s.on_workspaces(60, Ok(vec![ws("w1", "Alpha"), ws("w2", "beta")]));
    assert_eq!(req(&s, "Alpha"), ("lead".to_owned(), true));
    assert!(keys(&s).contains(&"w1/s:m1".to_owned()), "a typed filter unfolds the team");
    s.toggle_fold("w1/l:lead");
    assert!(keys(&s).contains(&"w1/s:m1".to_owned()), "and cannot fold it");
    assert!(!keys(&s).iter().any(|k| k == "w:w2"), "a workspace with no match is left out");
    s.set_query("alp");
    assert_eq!(req(&s, "Alpha"), (String::new(), true), "a filter that names the workspace lists all of it");
}

#[test]
fn the_keyboard_moves_folds_and_opens() {
    let mut s = loaded();
    // Nothing is under the cursor: down starts at the top.
    s.navigate(Nav::Down);
    assert_eq!(s.cursor(), Some("w:w1"));
    s.navigate(Nav::Down);
    assert_eq!(s.cursor(), Some("w1/l:lead"));
    s.navigate(Nav::Down);
    assert_eq!(s.cursor(), Some("w1/s:m1"));
    // Left on a leaf goes to its parent, the lead; left again folds it, right unfolds, right again goes in.
    s.navigate(Nav::Left);
    assert_eq!(s.cursor(), Some("w1/l:lead"));
    s.navigate(Nav::Left);
    assert!(!keys(&s).contains(&"w1/s:m1".to_owned()));
    s.navigate(Nav::Right);
    assert!(keys(&s).contains(&"w1/s:m1".to_owned()));
    s.navigate(Nav::Right);
    assert_eq!(s.cursor(), Some("w1/s:m1"));
    // Enter opens the session under the cursor.
    assert_eq!(s.activate_cursor().0.as_deref(), Some("m1"));
    // The ends are clamped.
    s.navigate(Nav::End);
    s.navigate(Nav::Down);
    assert_eq!(s.cursor(), keys(&s).last().map(String::as_str));
    s.navigate(Nav::Home);
    s.navigate(Nav::Up);
    assert_eq!(s.cursor(), Some("w:w1"));
}

#[test]
fn enter_on_show_more_reads_and_on_a_workspace_folds() {
    let mut s = loaded();
    let (open, reads) = s.activate("m:w1");
    assert!(open.is_none() && matches!(reads.as_slice(), [Read::Tree(r)] if r.shown_rows == 10));
    let (open, reads) = s.activate("w:w1");
    assert!(open.is_none() && reads.is_empty());
    assert!(!keys(&s).contains(&"w1/l:lead".to_owned()), "the workspace is folded");
    assert_eq!(s.activate("w1/s:c1").0.as_deref(), None, "a key no row has opens nothing");
}

#[test]
fn the_cursor_stays_on_its_row_across_a_read_and_falls_back_to_the_selection() {
    let mut s = loaded();
    s.set_cursor("w1/s:lone");
    s.on_tree(80, "w1", Ok(tree()));
    assert_eq!(s.cursor(), Some("w1/s:lone"));
    s.cursor = Some("gone".into());
    s.select("m2");
    s.navigate(Nav::Down);
    assert_eq!(s.cursor(), Some("w1/s:lone"), "with no row under the cursor, down moves on from the selected session");
}

#[test]
fn the_offline_demo_filters_by_title_and_reads_nothing() {
    let mut s = TreeState::offline(vec![(ws("d", "demo"), SessionTree { remaining: 0, ..tree() })]);
    assert!(s.signal(Signal::Workspaces).is_empty() && s.select("lone").is_empty());
    assert!(s.set_query("title lone").is_empty());
    let sessions = |s: &TreeState| s.rows().iter().filter_map(|r| r.session_id().map(str::to_owned)).collect::<Vec<_>>();
    assert_eq!(sessions(&s), ["lone"]);
    let mut on_branch = row("on-branch", RowState::Ready);
    on_branch.branch = "feat/Export".into();
    let open = vec![node("s:on-branch", NodeKind::Session, Some(on_branch), vec![])];
    let mut s = TreeState::offline(vec![(ws("d", "demo"), SessionTree { open, ..Default::default() })]);
    s.set_query("export");
    assert_eq!(sessions(&s), ["on-branch"], "the filter matches the branch, as the host's does");
}

#[test]
fn find_and_first_session_look_through_the_tree() {
    let s = loaded();
    assert_eq!(s.first_session().as_deref(), Some("lead"));
    assert_eq!(s.find_session("m2").map(|(w, r)| (w.id.as_str(), r.title.as_str())), Some(("w1", "title m2")));
    assert!(s.find_session("c2").is_some());
    assert!(s.find_session("nope").is_none());
    // The app opens on the first one at work, else on the first, which may be closed.
    let listing = |states: &[(&str, RowState)]| {
        let open = states.iter().map(|&(id, state)| node(&format!("s:{id}"), NodeKind::Session, Some(row(id, state)), vec![]));
        SessionTree { open: open.collect(), ..Default::default() }
    };
    let mut s = loaded();
    s.on_tree(96, "w1", Ok(listing(&[("done", RowState::Closed), ("busy", RowState::Running)])));
    assert_eq!(s.first_session().as_deref(), Some("busy"));
    s.on_tree(97, "w1", Ok(listing(&[("done", RowState::Closed), ("older", RowState::Closed)])));
    assert_eq!(s.first_session().as_deref(), Some("done"));
    // A closed one is not taken while a workspace is waited for: it may hold a running one.
    let mut s = TreeState::default();
    s.signal(Signal::Workspaces);
    s.on_workspaces(1, Ok(vec![ws("a", "a"), ws("b", "b")]));
    s.on_tree(2, "a", Ok(listing(&[("done", RowState::Closed)])));
    assert_eq!(s.first_session(), None);
    s.on_tree(3, "b", Err(failure()));
    assert_eq!(s.first_session().as_deref(), Some("done"), "a workspace that could not be read is not waited for");
    // A failed one asks for nothing now: it does not win over a newer idle one, only the state at work does.
    let mut s = loaded();
    s.on_tree(98, "w1", Ok(listing(&[("new", RowState::Ready), ("broke", RowState::Failed)])));
    assert_eq!(s.first_session().as_deref(), Some("new"));
    s.on_tree(99, "w1", Ok(listing(&[("new", RowState::Ready), ("asks", RowState::Waiting)])));
    assert_eq!(s.first_session().as_deref(), Some("asks"));
    // A workspace that never answers is waited for only until the wait is over.
    let mut s = TreeState::default();
    s.signal(Signal::Workspaces);
    s.on_workspaces(1, Ok(vec![ws("a", "a"), ws("b", "b")]));
    s.on_tree(2, "a", Ok(listing(&[("done", RowState::Closed)])));
    s.stop_waiting();
    assert_eq!(s.first_session().as_deref(), Some("done"));
}

#[test]
fn a_failed_read_marks_the_workspace_stale_until_the_next_good_one() {
    let mut s = loaded();
    let stale = |s: &TreeState| s.rows().iter().any(|r| matches!(&r.kind, RowKind::Workspace { id, stale: true, .. } if id == "w1"));
    assert!(!stale(&s));
    s.on_tree(90, "w1", Err(failure()));
    assert!(stale(&s));
    s.on_tree(91, "w1", Ok(tree()));
    assert!(!stale(&s));
}

#[test]
fn a_workspace_without_its_tree_says_loading_and_an_empty_filter_says_no_match() {
    let mut s = TreeState::default();
    s.signal(Signal::Workspaces);
    s.on_workspaces(1, Ok(vec![ws("w1", "Alpha")]));
    assert!(s.rows().iter().any(|r| matches!(r.kind, RowKind::Note("Loading…"))));
    s.on_tree(2, "w1", Ok(SessionTree::default()));
    assert!(!s.rows().iter().any(|r| matches!(r.kind, RowKind::Note(_))));
    s.set_query("zzz");
    s.on_tree(3, "w1", Ok(SessionTree::default()));
    assert!(s.rows().iter().any(|r| matches!(r.kind, RowKind::Note("No sessions match"))));
}

#[test]
fn folds_of_nodes_the_host_no_longer_lists_are_forgotten() {
    let mut s = loaded();
    s.toggle_fold("w1/l:lead");
    s.toggle_fold("w:w1");
    s.toggle_fold("w:w1");
    s.on_tree(95, "w1", Ok(SessionTree::default()));
    assert!(s.collapsed.is_empty(), "{:?}", s.collapsed);
}

#[test]
fn every_session_stands_directly_under_its_workspace_and_only_a_team_is_deeper() {
    let s = loaded();
    let depths: Vec<_> =
        s.rows().iter().filter(|r| r.key.starts_with("w1/") || r.key == "w:w1").map(|r| (r.key.clone(), r.depth)).collect();
    let expected = [("w:w1", 0), ("w1/l:lead", 1), ("w1/s:m1", 2), ("w1/s:m2", 2), ("w1/s:lone", 1), ("w1/s:c1", 1), ("w1/s:c2", 1)];
    assert_eq!(depths, expected.map(|(key, depth)| (key.to_owned(), depth)));
}

#[test]
fn the_keyboard_walks_from_a_session_back_to_its_workspace() {
    let mut s = loaded();
    s.set_cursor("w1/s:lone");
    s.navigate(Nav::Left);
    assert_eq!(s.cursor(), Some("w:w1"), "no branch row stands between them");
}

#[test]
fn the_rows_are_built_again_only_when_something_they_show_changed() {
    let mut s = loaded();
    let first = s.rows();
    assert!(Rc::ptr_eq(&first, &s.rows()));
    s.toggle_fold("w1/l:lead");
    assert!(!Rc::ptr_eq(&first, &s.rows()));
    let second = s.rows();
    s.navigate(Nav::Down);
    assert!(!Rc::ptr_eq(&second, &s.rows()), "the cursor is part of what is drawn");
}

#[test]
fn only_a_list_the_host_gave_says_which_workspaces_are_gone() {
    let mut s = TreeState::default();
    assert!(s.complete_list().is_none());
    s.signal(Signal::Workspaces);
    s.on_workspaces(1, Err(failure()));
    assert!(s.complete_list().is_none());
    let s = loaded();
    assert_eq!(s.complete_list(), Some(vec!["w1", "w2"]));
}
