use fugue_hostlink::{NodeKind, RowState, SessionTree};

use crate::arrivals::{Arrivals, TreeArrivals, MAX_KNOWN};
use crate::row_motion::ENTER_MS;
use crate::session_tree_model::tests::{failure, loaded, node, row, tree, ws};
use crate::session_tree_model::{Signal, TreeState};

fn faded(list: &Arrivals, key: &str, at: u64) -> bool {
    list.enter_fade(key, at).is_some()
}

fn session(arrivals: &TreeArrivals, id: &str) -> bool {
    arrivals.fade_at(id, 1000)
}

/// The sample tree with one more open session under its branch.
fn with(extra: &str) -> SessionTree {
    let mut listing = tree();
    listing.open.push(node(&format!("s:{extra}"), NodeKind::Session, Some(row(extra, RowState::Ready)), vec![]));
    listing
}

#[test]
fn what_a_list_first_shows_is_not_an_arrival_and_later_items_are() {
    let mut list = Arrivals::default();
    list.observe_at(&["a", "b"], &[], 0);
    assert!(!faded(&list, "a", 0) && !faded(&list, "b", 0));
    list.observe_at(&["a", "b", "c"], &[], 1000);
    assert!(faded(&list, "c", 1000) && !faded(&list, "a", 1000));
    // Seeing it again, or after it left and came back, starts nothing.
    list.observe_at(&["a"], &[], 2000);
    list.observe_at(&["a", "b", "c"], &[], 2001);
    assert!(!faded(&list, "c", 2001) && !faded(&list, "b", 2001));
}

#[test]
fn a_burst_fades_together_with_no_row_left_waiting() {
    let mut list = Arrivals::default();
    list.observe_at(&[], &[], 0);
    let keys: Vec<String> = (0..500).map(|i| format!("n{i}")).collect();
    list.observe_at(&keys.iter().map(String::as_str).collect::<Vec<_>>(), &[], 10);
    assert!(keys.iter().all(|k| list.enter_fade(k, 10).is_some_and(|fade| fade.delay_ms == 0)));
    assert!(keys.iter().all(|k| !faded(&list, k, 10 + ENTER_MS)));
}

#[test]
fn the_memory_of_items_is_bounded() {
    let mut list = Arrivals::default();
    list.observe_at(&["a"], &[], 0);
    let keys: Vec<String> = (0..MAX_KNOWN).map(|i| format!("n{i}")).collect();
    list.observe_at(&keys.iter().map(String::as_str).collect::<Vec<_>>(), &[], 10);
    assert!(!faded(&list, "n0", 10), "past the cap the list is taken as it stands");
}

#[test]
fn a_session_the_host_adds_fades_and_the_first_listing_does_not() {
    let mut s = loaded();
    let mut arrivals = TreeArrivals::default();
    arrivals.observe_at(&s, 0);
    assert!(!session(&arrivals, "lone"));
    s.on_tree(10, "w1", Ok(with("new")));
    arrivals.observe_at(&s, 1000);
    assert!(session(&arrivals, "new") && !session(&arrivals, "lone"));
}

#[test]
fn trees_that_answer_one_by_one_are_the_first_listing() {
    let mut s = TreeState::default();
    let mut arrivals = TreeArrivals::default();
    s.signal(Signal::Workspaces);
    arrivals.observe_at(&s, 0);
    s.on_workspaces(1, Ok(vec![ws("w1", "a")]));
    arrivals.observe_at(&s, 500);
    s.on_tree(2, "w1", Ok(tree()));
    arrivals.observe_at(&s, 1000);
    assert!(!session(&arrivals, "lone") && !session(&arrivals, "m1"));
}

#[test]
fn folding_filtering_and_show_more_bring_nothing_new() {
    let mut s = loaded();
    let mut arrivals = TreeArrivals::default();
    arrivals.observe_at(&s, 0);
    s.toggle_fold("w1/l:lead");
    arrivals.observe_at(&s, 900);
    s.toggle_fold("w1/l:lead");
    arrivals.observe_at(&s, 1000);
    assert!(!session(&arrivals, "m1"));

    // Listed while a filter is typed, then unfiltered: neither fades.
    s.set_query("x");
    s.on_tree(20, "w1", Ok(with("found")));
    arrivals.observe_at(&s, 1000);
    s.set_query("");
    s.on_tree(21, "w1", Ok(with("found")));
    arrivals.observe_at(&s, 1000);
    assert!(!session(&arrivals, "found"));

    s.show_more("w1");
    let mut listing = with("found");
    listing.open.push(node("s:old", NodeKind::Session, Some(row("old", RowState::Closed)), vec![]));
    s.on_tree(30, "w1", Ok(listing));
    arrivals.observe_at(&s, 1000);
    assert!(!session(&arrivals, "old"), "a closed session is history, also when it is reopened later");
}

#[test]
fn a_lost_host_starts_the_tree_over() {
    let mut s = loaded();
    let mut arrivals = TreeArrivals::default();
    arrivals.observe_at(&s, 0);
    s.clear();
    arrivals.observe_at(&s, 500);
    s.signal(Signal::Workspaces);
    s.on_workspaces(40, Ok(vec![ws("w1", "a")]));
    s.on_tree(41, "w1", Ok(with("while-away")));
    arrivals.observe_at(&s, 1000);
    assert!(!session(&arrivals, "while-away"));
}

#[test]
fn a_tree_is_waited_for_until_the_list_answers_or_fails() {
    let mut s = TreeState::default();
    assert!(!s.listed() && !s.list_failed());
    s.signal(Signal::Workspaces);
    s.on_workspaces(1, Err(failure()));
    assert!(!s.listed() && s.list_failed(), "a failure ends the wait");
    assert!(!s.retry_list().is_empty());
    assert!(!s.list_failed());
    s.on_workspaces(2, Ok(Vec::new()));
    assert!(s.listed(), "none is an answer");
}

#[test]
fn a_session_that_closes_while_it_fades_in_stops_fading() {
    let mut s = loaded();
    let mut arrivals = TreeArrivals::default();
    arrivals.observe_at(&s, 0);
    s.on_tree(10, "w1", Ok(with("new")));
    arrivals.observe_at(&s, 1000);
    assert!(session(&arrivals, "new"));
    let mut listing = tree();
    listing.open.push(node("s:new", NodeKind::Session, Some(row("new", RowState::Closed)), vec![]));
    s.on_tree(11, "w1", Ok(listing));
    arrivals.observe_at(&s, 1010);
    assert!(!arrivals.fade_at("new", 1010));
}

#[test]
fn what_show_more_brings_and_a_row_a_filter_selected_do_not_fade_in() {
    let listing = |ids: &[&str], remaining: u32| {
        let open = ids.iter().map(|id| node(&format!("s:{id}"), NodeKind::Session, Some(row(id, RowState::Ready)), vec![]));
        let rows_above = u32::try_from(ids.len()).unwrap();
        SessionTree { open: open.collect(), rows_above, remaining, ..Default::default() }
    };
    let mut s = loaded();
    let mut arrivals = TreeArrivals::default();
    s.on_tree(10, "w1", Ok(listing(&["a"], 9)));
    arrivals.observe_at(&s, 0);
    // "Show more": fewer are hidden, so what came with that is history, idle or not.
    s.on_tree(11, "w1", Ok(listing(&["a", "old"], 8)));
    arrivals.observe_at(&s, 1000);
    assert!(!session(&arrivals, "old"));
    // Selected through the filter, it appears below once the filter is cleared.
    s.set_query("older");
    s.on_tree(12, "w1", Ok(listing(&["older"], 0)));
    arrivals.observe_at(&s, 1000);
    s.set_query("");
    arrivals.observe_at(&s, 1000);
    s.on_tree(13, "w1", Ok(listing(&["a", "old", "older"], 7)));
    arrivals.observe_at(&s, 1000);
    assert!(!session(&arrivals, "older"));
    // A new session still does.
    s.on_tree(14, "w1", Ok(listing(&["new", "a", "old", "older"], 7)));
    arrivals.observe_at(&s, 1000);
    assert!(session(&arrivals, "new"));
}

/// A session made while "Show more" is on its way comes in one answer with what that brings.
#[test]
fn a_new_session_fades_though_show_more_brings_older_ones_with_it() {
    let listing = |ids: &[&str], remaining: u32| {
        let open = ids.iter().map(|id| node(&format!("s:{id}"), NodeKind::Session, Some(row(id, RowState::Ready)), vec![]));
        let rows_above = u32::try_from(ids.len()).unwrap();
        SessionTree { open: open.collect(), rows_above, remaining, ..Default::default() }
    };
    let mut s = loaded();
    let mut arrivals = TreeArrivals::default();
    s.on_tree(10, "w1", Ok(listing(&["a", "b"], 9)));
    arrivals.observe_at(&s, 0);
    s.on_tree(11, "w1", Ok(listing(&["made", "a", "b", "older"], 8)));
    arrivals.observe_at(&s, 1000);
    assert!(session(&arrivals, "made"));
    assert!(!session(&arrivals, "older"));
}
