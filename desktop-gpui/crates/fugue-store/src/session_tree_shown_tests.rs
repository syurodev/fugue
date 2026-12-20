//! Shown sessions: pinned in every read, and noticed when the host stops listing one.

use fugue_hostlink::SessionTree;

use super::*;
use crate::session_tree_model::tests::{loaded, ws};

fn ids(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| (*s).to_owned()).collect()
}

fn pinned_in_reads(reads: &[Read]) -> Vec<Vec<String>> {
    reads.iter().filter_map(|r| if let Read::Tree(t) = r { Some(t.pinned.clone()) } else { None }).collect()
}

#[test]
fn every_shown_session_is_pinned_with_the_selection() {
    let mut s = loaded();
    let reads = s.set_shown(&ids(&["lone", "m1"]));
    assert!(!reads.is_empty(), "a new set is read again so the host pins it");
    assert!(pinned_in_reads(&reads).iter().all(|p| p.contains(&"lone".to_owned()) && p.contains(&"m1".to_owned())));
    assert!(s.set_shown(&ids(&["lone", "m1"])).is_empty(), "the same set reads nothing");
    s.select("lone");
    assert_eq!(s.pinned(), ids(&["lone", "m1"]));
    s.select("c1");
    assert_eq!(s.pinned(), ids(&["lone", "m1", "c1"]));
}

#[test]
fn a_listed_session_that_leaves_a_complete_listing_is_gone() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone", "ghost"]));
    // `ghost` was never listed (a session a draft just started): not gone.
    assert!(s.reap().is_empty());
    // The tree answers without `lone`.
    settle(&mut s);
    s.on_tree(10, "w1", Ok(SessionTree::default()));
    assert_eq!(s.reap(), ids(&["lone"]));
    assert!(s.reap().is_empty(), "reported once");
}

#[test]
fn a_filter_a_failed_read_or_a_read_in_flight_is_not_a_deletion() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    assert!(s.reap().is_empty());
    settle(&mut s);
    s.set_query("zzz");
    s.on_tree(20, "w1", Ok(SessionTree::default()));
    assert!(s.reap().is_empty(), "a filter hides rows");
    s.set_query("");
    settle(&mut s);
    s.on_tree(30, "w1", Err(fugue_hostlink::RpcFailure { code: "unavailable".into() }));
    assert!(s.reap().is_empty(), "a failed read keeps the old list and proves nothing");
    // A workspace that appeared and is not read yet.
    s.on_workspaces(40, Ok(vec![ws("w1", "Alpha"), ws("w2", "beta"), ws("w3", "gamma")]));
    s.on_tree(50, "w1", Ok(SessionTree::default()));
    assert!(s.reap().is_empty(), "an unread workspace may hold it");
}

/// Ends the round the state is in, so the next answer is the only thing in flight.
fn settle(s: &mut TreeState) {
    s.pending = 0;
    s.dirty = false;
    s.dirty_workspaces = false;
    s.settling = false;
}
