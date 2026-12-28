//! How far a list reaches: what every read sends, and what an answer may take away.

use fugue_hostlink::{NodeKind, RowState, SessionTree, TreeRequest};

use super::*;
use crate::session_tree_model::tests::{failure, keys, loaded, node, row, ws};
use crate::session_tree_model::{Signal, TreeState};
use crate::session_tree_rows::{Nav, RowKind};

/// A listing of `ids`, all above "Show more", with the floor the host gave for it.
fn listing(ids: &[&str], remaining: u32, floor: &str) -> SessionTree {
    let open = ids.iter().map(|id| node(&format!("s:{id}"), NodeKind::Session, Some(row(id, RowState::Closed)), vec![]));
    let rows_above = u32::try_from(ids.len()).unwrap();
    SessionTree { open: open.collect(), rows_above, remaining, shown_floor: floor.into(), ..Default::default() }
}

fn requests(reads: Vec<Read>) -> Vec<TreeRequest> {
    reads.into_iter().filter_map(|read| if let Read::Tree(request) = read { Some(request) } else { None }).collect()
}

fn sent(s: &TreeState) -> (u32, String) {
    let reach = s.reach_of("w1");
    (reach.more, reach.floor)
}

#[test]
fn show_more_asks_for_a_page_past_what_is_listed_and_every_read_sends_it() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
    let shown = s.rows();
    let more = shown.iter().find(|r| matches!(r.kind, RowKind::ShowMore { remaining: 30, .. }));
    assert_eq!(more.map(|r| (r.key.as_str(), r.depth)), Some(("m:w1", 1)));
    assert_eq!(keys(&s).iter().position(|k| k == "m:w1"), Some(3), "after the sessions");
    let asked = requests(s.show_more("w1"));
    assert_eq!(asked.iter().map(|r| (r.shown_rows, r.shown_floor.as_str())).collect::<Vec<_>>(), [(10, "5/b")]);
    // A second press before the answer asks for the same page, and so does every read until it has come.
    assert_eq!(requests(s.show_more("w1"))[0].shown_rows, 10);
    s.signal(Signal::Trees);
    s.on_tree(11, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
    assert_eq!(sent(&s), (10, "5/b".to_owned()));
    s.on_tree(12, "w1", Ok(listing(&["a", "b", "c"], 20, "4/c")));
    assert_eq!(sent(&s), (0, "4/c".to_owned()), "asked once: a later read adds nothing");
}

#[test]
fn an_answer_to_a_read_sent_before_the_list_grew_is_read_again() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
    s.on_tree(11, "w1", Ok(listing(&["a", "b", "c", "d"], 28, "3/d")));
    // Asked before the longer answer arrived, so it reaches less far: what is shown stays.
    let again = requests(s.on_tree(12, "w1", Ok(listing(&["a", "b"], 30, "5/b"))));
    assert_eq!(again.iter().map(|r| r.shown_floor.as_str()).collect::<Vec<_>>(), ["3/d"]);
    assert!(s.rows().iter().any(|r| r.session_id() == Some("d")));
    // The host never answers above the floor it was sent, so this ends.
    assert!(s.on_tree(13, "w1", Ok(listing(&["a", "b", "c", "d"], 28, "3/d"))).is_empty());
    // A filtered answer has no floor and is shown as it is; the floor stays.
    assert!(s.on_tree(14, "w1", Ok(listing(&["d"], 0, ""))).is_empty());
    assert!(!s.rows().iter().any(|r| r.session_id() == Some("a")));
    assert_eq!(sent(&s).1, "3/d");
}

#[test]
fn a_lost_host_does_not_shorten_the_list() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
    s.show_more("w1");
    s.clear();
    s.reconnected();
    s.signal(Signal::Workspaces);
    let reads = requests(s.on_workspaces(20, Ok(vec![ws("w1", "Alpha")])));
    assert_eq!(reads.iter().map(|r| (r.shown_rows, r.shown_floor.as_str())).collect::<Vec<_>>(), [(10, "5/b")]);
}

#[test]
fn the_demo_keeps_its_older_sessions_behind_show_more_until_a_filter_or_show_more() {
    let mut tree = listing(&["a", "b", "old"], 1, "");
    tree.rows_above = 2;
    let old = tree.open[2].session.as_mut().unwrap();
    old.title = "Keychain notes".into();
    // Ready is as idle as closed: it is not listed below "Show more" for its state.
    old.state = RowState::Ready;
    let mut s = TreeState::offline(vec![(ws("d", "demo"), tree)]);
    let listed = |s: &TreeState| s.rows().iter().filter_map(|r| r.session_id().map(str::to_owned)).collect::<Vec<_>>();
    assert_eq!(listed(&s), ["a", "b"]);
    assert_eq!(s.quick_entries()[0].sessions, Some(3));
    s.set_query("keychain");
    assert_eq!(listed(&s), ["old"]);
    s.set_query("");
    s.show_more("d");
    assert_eq!(listed(&s), ["a", "b", "old"]);
    assert!(!keys(&s).contains(&"m:d".to_owned()));
}

#[test]
fn enter_on_show_more_puts_the_cursor_on_the_first_new_row() {
    // With rows still behind, and on the last page, where "Show more" goes away.
    for remaining in [8, 0] {
        let mut s = loaded();
        s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
        s.set_cursor("m:w1");
        assert_eq!(s.activate_cursor().1.len(), 1);
        let moved = s.moved();
        // An answer with nothing new yet leaves the cursor waiting.
        s.on_tree(11, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
        assert_eq!((s.cursor(), s.moved()), (Some("m:w1"), moved));
        s.on_tree(12, "w1", Ok(listing(&["a", "b", "c", "d"], remaining, "3/d")));
        assert_eq!((s.cursor(), s.moved()), (Some("w1/s:c"), moved + 1), "{remaining} left");
        s.navigate(Nav::Down);
        assert_eq!(s.cursor(), Some("w1/s:d"), "the next arrow goes on down the list");
    }
}

#[test]
fn a_cursor_moved_away_before_the_answer_stays_where_it_was_put() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
    s.set_cursor("m:w1");
    s.activate_cursor();
    s.navigate(Nav::Up);
    s.on_tree(11, "w1", Ok(listing(&["a", "b", "c"], 29, "4/c")));
    assert_eq!(s.cursor(), Some("w1/s:b"));
}

#[test]
fn the_demo_moves_the_cursor_to_the_new_row_at_once() {
    let mut tree = listing(&["a", "b", "old"], 1, "");
    tree.rows_above = 2;
    let mut s = TreeState::offline(vec![(ws("d", "demo"), tree)]);
    s.set_cursor("m:d");
    s.activate_cursor();
    assert_eq!(s.cursor(), Some("d/s:old"));
}

#[test]
fn a_read_that_fails_or_a_lost_host_forgets_the_show_more() {
    for lost in [false, true] {
        let mut s = loaded();
        s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
        s.set_cursor("m:w1");
        s.activate_cursor();
        match lost {
            true => s.clear(),
            // A failed read of another workspace is not this one's.
            false => {
                s.on_tree(11, "w2", Err(failure()));
                assert!(s.follow.is_some());
                s.on_tree(12, "w1", Err(failure()));
            }
        }
        assert!(s.follow.is_none(), "lost host: {lost}");
    }
}

#[test]
fn a_cursor_moved_away_and_back_no_longer_follows() {
    for moved_by in ["arrows", "a click", "a chevron"] {
        let mut s = loaded();
        s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
        s.set_cursor("m:w1");
        s.activate_cursor();
        match moved_by {
            "arrows" => {
                s.navigate(Nav::Up);
                s.navigate(Nav::Down);
            }
            // A click on "Show more" leaves the cursor where it is.
            "a click" => {
                s.activate("m:w1");
            }
            // The cursor is put back by hand: every way there through the store clears the follow by itself.
            _ => {
                s.toggle_key("w1");
                s.cursor = Some("m:w1".to_owned());
            }
        }
        s.on_tree(11, "w1", Ok(listing(&["a", "b", "c"], 29, "4/c")));
        assert_ne!(s.cursor(), Some("w1/s:c"), "{moved_by}");
    }
}

#[test]
fn a_new_connection_forgets_the_show_more() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(listing(&["a", "b"], 30, "5/b")));
    s.set_cursor("m:w1");
    s.activate_cursor();
    s.reconnected();
    assert!(s.follow.is_none());
}

/// A listing with the rows of `below` under "Show more".
fn split(above: &[&str], below: &[&str], remaining: u32, floor: &str) -> SessionTree {
    let ids: Vec<&str> = above.iter().chain(below).copied().collect();
    SessionTree { rows_above: u32::try_from(above.len()).unwrap(), ..listing(&ids, remaining, floor) }
}

fn w1_keys(s: &TreeState) -> Vec<String> {
    keys(s)
        .into_iter()
        .filter_map(|k| k.strip_prefix("w1/s:").map(str::to_owned).or_else(|| (k == "m:w1").then(|| "more".into())))
        .collect()
}

#[test]
fn the_older_rows_stand_below_show_more_and_every_read_pins_them() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(split(&["a", "b"], &["old", "older"], 7, "5/b")));
    assert_eq!(w1_keys(&s), ["a", "b", "more", "old", "older"]);
    assert_eq!(s.quick_entries().iter().find(|e| e.title == "Alpha").map(|e| e.sessions), Some(Some(11)));
    s.select("a");
    s.set_shown(&["older".to_owned()]);
    let reads = requests(s.show_more("w1"));
    // Oldest first, then the slots and the selection: the host's limit keeps the end.
    assert_eq!(reads[0].pinned, ["old", "older", "a"]);
    assert_eq!(reads[0].shown_rows, 10, "a page of hidden sessions, however many are listed");
    // A held row that "Show more" brought above the button is held by the floor, not by a pin.
    s.on_tree(11, "w1", Ok(split(&["a", "b", "c", "old"], &["older"], 5, "3/c")));
    assert_eq!(s.reach_of("w1").held, ["older"]);
}

#[test]
fn a_row_listed_below_is_not_taken_away_by_an_answer_that_lacks_it() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(split(&["a"], &["old"], 7, "5/a")));
    // Read before "old" was listed, or "old" is deleted: one more read, which pins it, tells.
    let again = requests(s.on_tree(11, "w1", Ok(split(&["a"], &[], 8, "5/a"))));
    assert_eq!(again.iter().map(|r| r.pinned.clone()).collect::<Vec<_>>(), [["old"]]);
    assert_eq!(w1_keys(&s), ["a", "more", "old"]);
    assert!(s.on_tree(12, "w1", Ok(split(&["a"], &[], 8, "5/a"))).is_empty());
    assert_eq!(w1_keys(&s), ["a", "more"], "it is gone");
    assert!(s.reach_of("w1").held.is_empty());
}

#[test]
fn enter_on_show_more_passes_over_a_row_that_was_listed_below() {
    // The page brings a row that was below, then new ones; or nothing but rows that were below.
    for (after, cursor) in [(split(&["a", "held", "c"], &[], 3, "3/c"), "w1/s:c"), (split(&["a", "held"], &[], 3, "3/h"), "w1/s:held")] {
        let mut s = loaded();
        s.on_tree(10, "w1", Ok(split(&["a"], &["held"], 4, "5/a")));
        s.set_cursor("m:w1");
        s.activate_cursor();
        s.on_tree(11, "w1", Ok(after));
        assert_eq!(s.cursor(), Some(cursor));
    }
}

#[test]
fn the_arrows_go_past_show_more_to_the_rows_below() {
    let mut s = loaded();
    s.on_tree(10, "w1", Ok(split(&["a"], &["old"], 4, "5/a")));
    s.set_cursor("w1/s:a");
    s.navigate(Nav::Down);
    s.navigate(Nav::Down);
    assert_eq!(s.cursor(), Some("w1/s:old"));
}

#[test]
fn the_app_opens_on_a_session_at_work_wherever_it_is_listed() {
    let mut s = loaded();
    let mut tree = split(&["a", "b"], &["busy"], 4, "5/b");
    tree.open[2].session = Some(row("busy", RowState::Running));
    tree.open[1].session = Some(row("b", RowState::Ready));
    s.on_tree(10, "w1", Ok(tree));
    assert_eq!(s.first_session().as_deref(), Some("busy"), "ready is as idle as closed");
}

#[test]
fn the_demo_show_more_adds_ten_hidden_sessions_and_does_not_count_those_listed_below() {
    let ids: Vec<String> = (0..30).map(|n| format!("s{n}")).collect();
    let mut tree = listing(&ids.iter().map(String::as_str).collect::<Vec<_>>(), 18, "");
    tree.rows_above = 10;
    // Two of the next ten are at work, so they are listed below already.
    for at in [12, 14] {
        tree.open[at].session.as_mut().unwrap().state = RowState::Running;
    }
    let mut s = TreeState::offline(vec![(ws("d", "demo"), tree)]);
    let hidden = |s: &TreeState| {
        s.rows().iter().find_map(|r| match r.kind {
            RowKind::ShowMore { remaining, .. } => Some(remaining),
            _ => None,
        })
    };
    assert_eq!(hidden(&s), Some(18));
    s.show_more("d");
    assert_eq!(hidden(&s), Some(8));
}
