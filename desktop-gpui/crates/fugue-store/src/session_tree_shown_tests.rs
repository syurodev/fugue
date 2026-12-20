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

/// A complete, unfiltered listing in which no workspace lists anything.
fn empty_listing(s: &mut TreeState, seq: u64) {
    settle(s);
    s.on_tree(seq, "w1", Ok(SessionTree::default()));
    s.on_tree(seq, "w2", Ok(SessionTree::default()));
}

fn gone(s: &mut TreeState) -> Vec<String> {
    s.reap().0
}

#[test]
fn a_listed_session_missing_from_two_complete_listings_in_a_row_is_gone() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone", "ghost"]));
    // `ghost` was never listed (a session a draft just started): never gone.
    assert!(gone(&mut s).is_empty());
    empty_listing(&mut s, 10);
    assert!(gone(&mut s).is_empty(), "one listing without it proves nothing");
    empty_listing(&mut s, 11);
    assert_eq!(gone(&mut s), ids(&["lone"]));
    assert!(gone(&mut s).is_empty(), "reported once");
}

#[test]
fn a_listing_that_has_the_session_again_starts_the_count_over() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    assert!(gone(&mut s).is_empty());
    empty_listing(&mut s, 10);
    assert!(gone(&mut s).is_empty());
    settle(&mut s);
    s.on_tree(11, "w1", Ok(crate::session_tree_model::tests::tree()));
    assert!(gone(&mut s).is_empty());
    empty_listing(&mut s, 12);
    assert!(gone(&mut s).is_empty(), "the first miss after a listing that had it");
    empty_listing(&mut s, 13);
    assert_eq!(gone(&mut s), ids(&["lone"]));
}

#[test]
fn a_filter_a_failed_read_or_a_read_in_flight_is_not_a_deletion() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    assert!(gone(&mut s).is_empty());
    settle(&mut s);
    s.set_query("zzz");
    for seq in [20, 21, 22] {
        s.on_tree(seq, "w1", Ok(SessionTree::default()));
        assert!(gone(&mut s).is_empty(), "a filter hides rows");
    }
    s.set_query("");
    settle(&mut s);
    for seq in [30, 31, 32] {
        s.on_tree(seq, "w1", Err(fugue_hostlink::RpcFailure { code: "unavailable".into() }));
        assert!(gone(&mut s).is_empty(), "a failed read keeps the old list and proves nothing");
    }
    // A workspace that appeared and is not read yet.
    s.on_workspaces(40, Ok(vec![ws("w1", "Alpha"), ws("w2", "beta"), ws("w3", "gamma")]));
    for seq in [50, 51, 52] {
        s.on_tree(seq, "w1", Ok(SessionTree::default()));
        assert!(gone(&mut s).is_empty(), "an unread workspace may hold it");
    }
}

#[test]
fn a_shown_session_keeps_its_title_and_workspace_while_a_filter_hides_its_row() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone", "m1"]));
    assert!(gone(&mut s).is_empty());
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

#[test]
fn a_first_miss_asks_for_the_confirming_round_by_itself() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    assert!(s.reap().1.is_empty(), "listed: nothing to confirm");
    empty_listing(&mut s, 10);
    let (gone, reads) = s.reap();
    assert!(gone.is_empty());
    assert_eq!(pinned_in_reads(&reads).len(), s.workspaces().len(), "no further event needed: every workspace is read again");
    // The confirming round answers without it too.
    empty_listing(&mut s, 11);
    assert_eq!(s.reap().0, ids(&["lone"]));
}

#[test]
fn another_workspace_answering_alone_does_not_confirm_a_deletion() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    gone(&mut s);
    empty_listing(&mut s, 10);
    assert!(gone(&mut s).is_empty());
    // A direct read of w2 alone (a fold, show more) while w1's tree is unchanged.
    settle(&mut s);
    s.on_tree(11, "w2", Ok(SessionTree::default()));
    assert!(gone(&mut s).is_empty(), "w1 has not answered again");
    s.on_tree(12, "w1", Ok(SessionTree::default()));
    assert_eq!(gone(&mut s), ids(&["lone"]));
}

#[test]
fn a_session_added_to_the_shown_set_is_looked_at_even_when_the_tree_did_not_move() {
    let mut s = loaded();
    s.set_shown(&ids(&["lone"]));
    gone(&mut s);
    // The tree has not moved since the last look; the new set clears the gate, so the next look records m1's label.
    s.set_shown(&ids(&["lone", "m1"]));
    gone(&mut s);
    settle(&mut s);
    s.set_query("zzz");
    s.on_tree(70, "w1", Ok(SessionTree::default()));
    assert_eq!(s.session_label("m1"), Some(("title m1".to_owned(), "Alpha".to_owned())));
}

#[test]
fn a_restored_session_the_host_never_lists_is_reaped_after_the_confirming_rounds() {
    let mut s = loaded();
    s.set_shown(&ids(&["ghost"]));
    s.expect_listed(&ids(&["ghost"]));
    assert!(gone(&mut s).is_empty(), "no complete listing yet");
    empty_listing(&mut s, 10);
    assert!(gone(&mut s).is_empty(), "one listing without it proves nothing");
    empty_listing(&mut s, 11);
    assert_eq!(gone(&mut s), ids(&["ghost"]));
    assert!(gone(&mut s).is_empty(), "reported once");
}

#[test]
fn a_session_that_was_not_expected_stays_even_when_never_listed() {
    let mut s = loaded();
    s.set_shown(&ids(&["ghost"]));
    empty_listing(&mut s, 10);
    empty_listing(&mut s, 11);
    assert!(gone(&mut s).is_empty());
}
