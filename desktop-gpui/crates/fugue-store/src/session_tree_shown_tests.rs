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

/// A complete, unfiltered listing in which `w1` lists nothing.
fn empty_listing(s: &mut TreeState, seq: u64) {
    settle(s);
    s.on_tree(seq, "w1", Ok(SessionTree::default()));
}

#[test]
fn a_listed_session_missing_from_two_complete_listings_in_a_row_is_gone() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone", "ghost"]));
    // `ghost` was never listed (a session a draft just started): never gone.
    assert!(s.reap().is_empty());
    empty_listing(&mut s, 10);
    assert!(s.reap().is_empty(), "one listing without it proves nothing");
    empty_listing(&mut s, 11);
    assert_eq!(s.reap(), ids(&["lone"]));
    assert!(s.reap().is_empty(), "reported once");
}

#[test]
fn a_listing_that_has_the_session_again_starts_the_count_over() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    assert!(s.reap().is_empty());
    empty_listing(&mut s, 10);
    assert!(s.reap().is_empty());
    settle(&mut s);
    s.on_tree(11, "w1", Ok(crate::session_tree_model::tests::tree()));
    assert!(s.reap().is_empty());
    empty_listing(&mut s, 12);
    assert!(s.reap().is_empty(), "the first miss after a listing that had it");
    empty_listing(&mut s, 13);
    assert_eq!(s.reap(), ids(&["lone"]));
}

#[test]
fn a_filter_a_failed_read_or_a_read_in_flight_is_not_a_deletion() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    assert!(s.reap().is_empty());
    settle(&mut s);
    s.set_query("zzz");
    for seq in [20, 21, 22] {
        s.on_tree(seq, "w1", Ok(SessionTree::default()));
        assert!(s.reap().is_empty(), "a filter hides rows");
    }
    s.set_query("");
    settle(&mut s);
    for seq in [30, 31, 32] {
        s.on_tree(seq, "w1", Err(fugue_hostlink::RpcFailure { code: "unavailable".into() }));
        assert!(s.reap().is_empty(), "a failed read keeps the old list and proves nothing");
    }
    // A workspace that appeared and is not read yet.
    s.on_workspaces(40, Ok(vec![ws("w1", "Alpha"), ws("w2", "beta"), ws("w3", "gamma")]));
    for seq in [50, 51, 52] {
        s.on_tree(seq, "w1", Ok(SessionTree::default()));
        assert!(s.reap().is_empty(), "an unread workspace may hold it");
    }
}

#[test]
fn a_shown_session_keeps_its_title_and_workspace_while_a_filter_hides_its_row() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone", "m1"]));
    assert!(s.reap().is_empty());
    assert_eq!(s.session_label("lone"), Some(("title lone".to_owned(), "Alpha".to_owned())));
    settle(&mut s);
    s.set_query("zzz");
    s.on_tree(60, "w1", Ok(SessionTree::default()));
    assert!(s.find_session("lone").is_none());
    assert_eq!(s.session_label("lone"), Some(("title lone".to_owned(), "Alpha".to_owned())));
    assert_eq!(s.session_label("m1"), Some(("title m1".to_owned(), "Alpha".to_owned())));
    // Only shown sessions are remembered: one that leaves the set is forgotten.
    s.set_shown(&ids(&["m1"]));
    assert_eq!(s.session_label("lone"), None);
    assert!(s.session_label("m1").is_some());
}

#[test]
fn only_a_session_added_to_the_shown_set_reads_the_trees() {
    let mut s = loaded();
    let workspaces = s.workspaces().len();
    let round = |reads: Vec<Read>| reads.iter().filter(|r| matches!(r, Read::Tree(_))).count();
    assert_eq!(round(s.set_shown(&ids(&["lone", "m1"]))), workspaces, "an added session is one round");
    settle(&mut s);
    assert_eq!(round(s.set_shown(&ids(&["m1", "lone"]))), 0, "a swap reads nothing");
    assert_eq!(round(s.set_shown(&ids(&["m1"]))), 0, "closing a slot reads nothing");
    assert_eq!(round(s.set_shown(&ids(&["m1", "m2"]))), workspaces, "adding another is one round");
}

/// Ends the round the state is in, so the next answer is the only thing in flight.
fn settle(s: &mut TreeState) {
    s.pending = 0;
    s.dirty = false;
    s.dirty_workspaces = false;
    s.settling = false;
}
