//! Quick Open's entries and the workspace reveal, as plain tests over the tree state.

use fugue_hostlink::{Recency, SidebarView};

use super::*;
use crate::session_tree_model::tests::{loaded, ws};
use crate::session_tree_model::Signal;

fn session_ids(entries: &[QuickEntry]) -> Vec<&str> {
    entries
        .iter()
        .filter_map(|e| match &e.target {
            QuickTarget::Session(id) => Some(id.as_str()),
            QuickTarget::Workspace(_) => None,
        })
        .collect()
}

#[test]
fn quick_entries_list_workspaces_first_then_every_session_in_tree_order() {
    let entries = loaded().quick_entries();
    let workspaces: Vec<_> =
        entries.iter().take_while(|e| matches!(e.target, QuickTarget::Workspace(_))).map(|e| e.title.as_str()).collect();
    assert_eq!(workspaces, ["Alpha", "beta"], "workspaces come first, sorted as the sidebar sorts them");
    assert_eq!(
        session_ids(&entries),
        ["lead", "m1", "m2", "lone", "c1", "c2"],
        "the listed sessions in the tree's order, closed ones among them"
    );
}

#[test]
fn a_session_entry_carries_its_title_workspace_and_status_and_a_workspace_its_session_count() {
    let entries = loaded().quick_entries();
    let lone = entries.iter().find(|e| e.target == QuickTarget::Session("lone".into()));
    assert_eq!(lone.map(|e| (e.title.as_str(), e.workspace.as_str(), e.state)), Some(("title lone", "Alpha", Some(RowState::Ready))));
    assert_eq!(lone.map(|e| e.status_line.as_str()), Some("ready"));
    let alpha = entries.iter().find(|e| e.target == QuickTarget::Workspace("w1".into()));
    assert_eq!(alpha.map(|e| e.sessions), Some(Some(16)), "the 6 listed and the 10 the host counts behind Show more");
}

/// A list under an activity filter counts what the filter lets through, which is not what the workspace holds.
#[test]
fn a_workspace_has_no_count_under_an_activity_filter() {
    let mut state = loaded();
    state.set_view(SidebarView { order: Default::default(), recency: Recency::Week });
    state.on_tree(20, "w1", Ok(crate::session_tree_model::tests::tree()));
    let counts: Vec<_> = state.quick_entries().into_iter().filter(|e| e.title == "Alpha").map(|e| e.sessions).collect();
    assert_eq!(counts, [None]);
}

#[test]
fn a_workspace_without_an_id_is_not_listed_but_its_sessions_are() {
    let mut state = TreeState::default();
    state.signal(Signal::Workspaces);
    state.on_workspaces(1, Ok(vec![ws("", "anon")]));
    state.on_tree(2, "", Ok(crate::session_tree_model::tests::tree()));
    let entries = state.quick_entries();
    assert!(entries.iter().all(|e| !matches!(e.target, QuickTarget::Workspace(_))));
    assert!(!session_ids(&entries).is_empty());
}

#[test]
fn nothing_is_listed_before_the_first_answer() {
    assert!(TreeState::default().quick_entries().is_empty());
}

#[test]
fn revealing_a_workspace_unfolds_it_and_moves_the_cursor_there() {
    let mut state = loaded();
    state.toggle_fold("w:w1");
    assert!(!state.rows().iter().any(|r| r.session_id() == Some("lone")), "folded: its sessions are not rows");
    assert!(state.reveal_workspace("w1"));
    assert!(state.pressed("w:w1").is_none(), "unfolding it for the user is no press of its chevron");
    assert!(state.rows().iter().any(|r| r.session_id() == Some("lone")));
    assert_eq!(state.cursor(), Some("w:w1"));
}

#[test]
fn a_chevron_press_is_remembered_by_the_rows_key() {
    let mut state = loaded();
    state.toggle_key("w:w1");
    assert!(state.pressed("w:w1").is_some());
}

#[test]
fn revealing_an_unknown_workspace_changes_nothing() {
    let mut state = loaded();
    let rev = state.rev;
    assert!(!state.reveal_workspace("nope"));
    assert_eq!((state.rev, state.cursor()), (rev, None));
}
