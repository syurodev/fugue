//! The tree state's transitions as plain tests: coalescing, ordering, selection, folding, paging and the keyboard.

use fugue_hostlink::{NodeKind, RowState, RpcFailure, SessionTree, TreeNode, TreeRow, VendorKind, Workspace};

use super::*;
use crate::session_tree_rows::{Nav, RowKind};

fn row(id: &str, state: RowState) -> TreeRow {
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
    }
}

fn node(key: &str, kind: NodeKind, session: Option<TreeRow>, children: Vec<TreeNode>) -> TreeNode {
    TreeNode {
        key: key.into(),
        kind,
        session,
        branch: if kind == NodeKind::Branch { "main".into() } else { String::new() },
        worktree_folder: String::new(),
        children,
        member_count: 0,
        combined: None,
        session_count: 0,
    }
}

/// A branch holding a team (a lead and two members) and a lone session; two closed sessions in the fold.
fn tree() -> SessionTree {
    let members = vec![
        node("s:m1", NodeKind::Member, Some(row("m1", RowState::Running)), vec![]),
        node("s:m2", NodeKind::Member, Some(row("m2", RowState::Ready)), vec![]),
    ];
    let lead = node("l:lead", NodeKind::Lead, Some(row("lead", RowState::Running)), members);
    let lone = node("s:lone", NodeKind::Session, Some(row("lone", RowState::Ready)), vec![]);
    SessionTree {
        open: vec![node("b:main", NodeKind::Branch, None, vec![lead, lone])],
        closed: vec![row("c1", RowState::Closed), row("c2", RowState::Closed)],
        closed_count: 12,
        closed_remaining: 10,
        ..Default::default()
    }
}

fn ws(id: &str, name: &str) -> Workspace {
    Workspace { id: id.into(), name: name.into() }
}

fn failure() -> RpcFailure {
    RpcFailure { code: "unavailable".into() }
}

/// A state that has read two workspaces and their trees.
fn loaded() -> TreeState {
    let mut s = TreeState::default();
    assert_eq!(s.signal(), vec![Read::Workspaces]);
    let reads = s.on_workspaces(1, Ok(vec![ws("w2", "beta"), ws("w1", "Alpha")]));
    assert_eq!(reads.len(), 2);
    s.on_tree(2, "w1", Ok(tree()));
    s.on_tree(3, "w2", Ok(SessionTree::default()));
    s
}

/// The query and filtering flag sent for the workspace of that name.
fn req(s: &TreeState, name: &str) -> (String, bool) {
    let r = s.request(s.workspaces().iter().find(|w| w.name == name).unwrap_or_else(|| panic!("no workspace {name}")));
    (r.query, r.filtering)
}

fn keys(s: &TreeState) -> Vec<String> {
    s.rows().into_iter().map(|r| r.key).collect()
}

#[test]
fn signals_coalesce_into_one_round_and_one_more_when_the_round_ends() {
    let mut s = TreeState::default();
    assert_eq!(s.signal(), vec![Read::Workspaces]);
    for _ in 0..5 {
        assert!(s.signal().is_empty(), "a signal while a read is in flight only marks the state dirty");
    }
    let reads = s.on_workspaces(1, Ok(vec![ws("w1", "a")]));
    assert_eq!(reads.len(), 1, "the round goes on to the trees; the dirty mark waits for the last answer");
    let again = s.on_tree(2, "w1", Ok(SessionTree::default()));
    assert_eq!(again, vec![Read::Workspaces], "five signals cost one more round, not five");
    s.on_workspaces(3, Ok(vec![ws("w1", "a")]));
    assert!(s.on_tree(4, "w1", Ok(SessionTree::default())).is_empty());
    assert_eq!(s.signal(), vec![Read::Workspaces], "idle again: the next signal reads at once");
}

#[test]
fn an_answer_older_than_the_newest_applied_is_dropped() {
    let mut s = loaded();
    let newer = SessionTree { closed_count: 7, ..Default::default() };
    s.toggle_closed("w1");
    s.on_tree(9, "w1", Ok(newer));
    s.on_tree(5, "w1", Ok(tree()));
    assert_eq!(s.workspaces()[0].tree.as_ref().map(|t| t.closed_count), Some(7), "seq 5 came after seq 9 and is dropped");
    s.on_tree(9, "w1", Ok(tree()));
    assert_eq!(s.workspaces()[0].tree.as_ref().map(|t| t.closed_count), Some(7), "an equal number is not newer");
}

#[test]
fn a_failure_keeps_the_last_tree_and_blocks_older_answers() {
    let mut s = loaded();
    s.on_tree(10, "w1", Err(failure()));
    assert!(s.workspaces()[0].tree.is_some(), "the last tree stays on screen");
    s.on_tree(8, "w1", Ok(SessionTree { closed_count: 1, ..Default::default() }));
    assert_eq!(s.workspaces()[0].tree.as_ref().map(|t| t.closed_count), Some(12));
    s.on_workspaces(4, Err(failure()));
    assert_eq!(s.workspaces().len(), 2);
}

#[test]
fn workspaces_are_sorted_by_name_and_keep_their_state_across_reads() {
    let mut s = loaded();
    assert_eq!(s.workspaces().iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["Alpha", "beta"]);
    s.toggle_closed("w1");
    s.show_more("w1");
    s.signal();
    s.on_workspaces(20, Ok(vec![ws("w1", "Alpha 2")]));
    assert_eq!(s.workspaces().len(), 1, "a workspace the host no longer lists is gone");
    assert_eq!((s.workspaces()[0].name.as_str(), s.workspaces()[0].closed_open, s.workspaces()[0].pages), ("Alpha 2", true, 2));
    assert!(s.workspaces()[0].tree.is_some(), "the tree is kept while the next read is on its way");
}

#[test]
fn a_stale_workspaces_answer_is_dropped_but_still_counts_as_answered() {
    let mut s = TreeState::default();
    s.signal();
    s.on_workspaces(7, Ok(vec![ws("w1", "a")]));
    s.on_tree(8, "w1", Ok(SessionTree::default()));
    s.signal();
    let reads = s.on_workspaces(3, Ok(vec![ws("other", "x")]));
    assert!(reads.is_empty());
    assert_eq!(s.workspaces()[0].id, "w1");
    assert_eq!(s.signal(), vec![Read::Workspaces], "nothing is left in flight");
}

#[test]
fn a_new_connection_forgets_what_was_in_flight() {
    let mut s = TreeState::default();
    s.signal();
    assert!(s.signal().is_empty());
    assert_eq!(s.reconnected(), vec![Read::Workspaces]);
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
fn a_closed_selection_is_pinned_and_read_again() {
    let mut s = loaded();
    s.toggle_closed("w1");
    let reads = s.select("c1");
    match reads.as_slice() {
        [Read::Tree(req)] => {
            assert_eq!(req.pinned, ["c1"]);
            assert_eq!(req.seen, ["c1"]);
            assert!(req.closed_expanded);
        }
        other => panic!("expected one tree read, got {other:?}"),
    }
}

#[test]
fn folding_a_branch_or_a_lead_is_client_state_and_hides_the_children() {
    let mut s = loaded();
    let all = keys(&s);
    assert!(all.contains(&"w1/s:m1".to_owned()));
    s.toggle_fold("w1/l:lead");
    assert!(!keys(&s).contains(&"w1/s:m1".to_owned()));
    assert!(keys(&s).contains(&"w1/s:lone".to_owned()));
    s.toggle_fold("w1/b:main");
    assert!(!keys(&s).contains(&"w1/s:lone".to_owned()));
    // The fold is kept by key, so a read does not unfold it.
    s.on_tree(40, "w1", Ok(tree()));
    assert!(!keys(&s).contains(&"w1/s:lone".to_owned()));
}

#[test]
fn the_closed_fold_and_its_pages_are_sent_with_every_read() {
    let mut s = loaded();
    let rows = s.rows();
    assert!(rows.iter().any(|r| matches!(r.kind, RowKind::ClosedFold { count: 12, .. }) && r.expanded == Some(false)));
    assert!(!rows.iter().any(|r| matches!(r.kind, RowKind::Closed(_))), "a closed fold shows nothing until it is opened");
    let Some(Read::Tree(open)) = s.toggle_closed("w1").pop() else { panic!("no read") };
    assert!(open.closed_expanded && open.closed_pages == 1);
    let Some(Read::Tree(more)) = s.show_more("w1").pop() else { panic!("no read") };
    assert_eq!(more.closed_pages, 2);
    s.on_tree(50, "w1", Ok(tree()));
    s.on_tree(51, "w1", Ok(tree()));
    let rows = s.rows();
    assert!(rows.iter().any(|r| matches!(r.kind, RowKind::Closed(_))));
    assert!(rows.iter().any(|r| matches!(r.kind, RowKind::ShowMore { remaining: 10, .. })));
    let Some(Read::Tree(shut)) = s.toggle_closed("w1").pop() else { panic!("no read") };
    assert!(!shut.closed_expanded && shut.closed_pages == 1, "closing the fold starts paging over");
}

#[test]
fn a_filter_is_the_hosts_and_forces_every_row_open() {
    let mut s = loaded();
    s.toggle_fold("w1/l:lead");
    assert_eq!(s.set_query("  lead "), vec![Read::Workspaces]);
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
    assert_eq!(s.cursor(), Some("w1/b:main"));
    s.navigate(Nav::Down);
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
fn enter_on_the_closed_section_and_show_more_reads_and_on_a_workspace_folds() {
    let mut s = loaded();
    let (open, reads) = s.activate("f:w1");
    assert!(open.is_none() && reads.len() == 1, "the closed section is the host's: it is read");
    s.on_tree(70, "w1", Ok(tree()));
    let (_, reads) = s.activate("m:w1");
    assert!(matches!(reads.as_slice(), [Read::Tree(r)] if r.closed_pages == 2));
    let (open, reads) = s.activate("w:w1");
    assert!(open.is_none() && reads.is_empty());
    assert!(!keys(&s).contains(&"w1/b:main".to_owned()), "the workspace is folded");
    assert_eq!(s.activate("c:c1").0.as_deref(), None, "a key no row has opens nothing");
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
    let mut s = TreeState::offline(vec![(ws("d", "demo"), tree())]);
    assert!(s.signal().is_empty() && s.select("lone").is_empty());
    assert!(s.set_query("title lone").is_empty());
    let sessions: Vec<_> = s.rows().iter().filter_map(|r| r.session_id().map(str::to_owned)).collect();
    assert_eq!(sessions, ["lone"]);
}

#[test]
fn find_and_first_session_look_through_the_tree_and_the_fold() {
    let s = loaded();
    assert_eq!(s.first_session().as_deref(), Some("lead"));
    assert_eq!(s.find_session("m2").map(|(w, r)| (w.id.as_str(), r.title.as_str())), Some(("w1", "title m2")));
    assert!(s.find_session("c2").is_some());
    assert!(s.find_session("nope").is_none());
}
