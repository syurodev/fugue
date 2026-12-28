//! Quick Open's search of the sessions that are not listed.

use fugue_hostlink::{NodeKind, RowState, SessionTree, TreeRequest};

use super::*;
use crate::session_tree_model::tests::{failure, loaded, node, row};
use crate::session_tree_quick::QuickTarget;

fn found(ids: &[&str]) -> SessionTree {
    let open = ids.iter().map(|id| node(&format!("s:{id}"), NodeKind::Session, Some(row(id, RowState::Closed)), vec![]));
    SessionTree { open: open.collect(), ..Default::default() }
}

fn asked(reads: Vec<Read>) -> Vec<TreeRequest> {
    reads.into_iter().filter_map(|read| if let Read::Search(request) = read { Some(request) } else { None }).collect()
}

fn sessions(s: &TreeState) -> Vec<String> {
    let ids = s.quick_entries().into_iter();
    ids.filter_map(|entry| if let QuickTarget::Session(id) = entry.target { Some(id) } else { None }).collect()
}

#[test]
fn the_host_is_asked_with_the_text_and_what_it_finds_joins_the_entries_once() {
    let mut s = loaded();
    let listed = sessions(&s);
    let reads = asked(s.set_search(" old "));
    assert_eq!(reads.iter().map(|r| (r.query.as_str(), r.filtering)).collect::<Vec<_>>(), [("old", true), ("old", true)]);
    // One of those found is listed already.
    s.on_search(5, "w1", Ok(found(&["lone", "hidden"])));
    let now = sessions(&s);
    assert_eq!(now.iter().filter(|id| *id == "lone").count(), 1);
    assert_eq!(now.len(), listed.len() + 1);
    assert!(now.contains(&"hidden".to_owned()));
    // The sidebar is as it was, and a closed Quick Open forgets.
    assert!(!s.rows().iter().any(|r| r.session_id() == Some("hidden")));
    s.set_search("");
    assert_eq!(sessions(&s), listed);
}

#[test]
fn a_text_that_names_a_workspace_finds_all_its_sessions() {
    let mut s = loaded();
    let reads = asked(s.set_search("alph"));
    assert_eq!(reads.iter().map(|r| r.query.as_str()).collect::<Vec<_>>(), ["", "alph"]);
}

#[test]
fn typing_during_a_round_asks_once_more_after_it_and_an_old_answer_never_replaces_a_newer_one() {
    let mut s = loaded();
    s.set_search("a");
    assert!(s.set_search("ab").is_empty() && s.set_search("abc").is_empty(), "one round at a time");
    assert!(!s.on_search(7, "w1", Ok(found(&["new"]))), "the round has not ended");
    assert!(s.on_search(8, "w2", Err(failure())), "it ended behind what is typed");
    let again = asked(s.search_settled());
    assert_eq!(again.iter().map(|r| r.query.as_str()).collect::<Vec<_>>(), ["abc", "abc"]);
    s.on_search(6, "w1", Ok(found(&["stale"])));
    assert!(sessions(&s).contains(&"new".to_owned()) && !sessions(&s).contains(&"stale".to_owned()));
}

#[test]
fn a_new_connection_does_not_wait_for_the_reads_of_the_old_one() {
    let mut s = loaded();
    s.set_search("a");
    s.reconnected();
    assert_eq!(asked(s.set_search("ab")).len(), 2);
}

#[test]
fn the_demo_finds_the_sessions_behind_show_more() {
    let mut tree = found(&["a", "old"]);
    tree.rows_above = 1;
    tree.remaining = 1;
    let mut s = TreeState::offline(vec![(crate::session_tree_model::tests::ws("d", "demo"), tree)]);
    assert_eq!(sessions(&s), ["a"]);
    assert!(s.set_search("old").is_empty());
    assert_eq!(sessions(&s), ["a", "old"]);
}
