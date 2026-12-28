//! The orders and the activity filter of the sidebar's list (FUG-693).

use super::*;

const NOW: &str = "2026-12-26T12:00:00Z";

/// `count` sessions, `s00` created first; all closed, last active `n` hours after the month began.
fn aged(count: usize) -> Vec<View> {
    let mut views = history(count, &[]);
    for (n, view) in views.iter_mut().enumerate() {
        view.updated_at = format!("2026-12-01T{n:02}:00:00Z");
    }
    views
}

fn sorted(sort: pb::SessionSort) -> pb::ListSessionTreeRequest {
    pb::ListSessionTreeRequest { sort: sort.into(), ..Default::default() }
}

fn by_activity() -> pb::ListSessionTreeRequest {
    sorted(pb::SessionSort::SESSION_SORT_ACTIVITY)
}

fn by_name() -> pb::ListSessionTreeRequest {
    sorted(pb::SessionSort::SESSION_SORT_NAME)
}

fn titled(titles: &[&str]) -> Vec<View> {
    let mut views = history(titles.len(), &[]);
    for (view, title) in views.iter_mut().zip(titles) {
        view.title = (*title).to_owned();
    }
    views
}

fn titles(tree: &build::Tree) -> Vec<&str> {
    tree.open.iter().map(|node| node.session.title.as_str()).collect()
}

#[test]
fn last_activity_puts_the_session_used_last_first_and_pages_by_it() {
    let mut views = aged(20);
    "2026-12-20T00:00:00Z".clone_into(&mut views[0].updated_at);
    let tree = built(&views, &[], &by_activity());
    assert_eq!(open_ids(&tree)[..3], ["s00", "s19", "s18"]);
    assert_eq!((tree.rows_above, tree.remaining), (10, 10));
    // A hidden one that is used comes up; with the floor, none is pushed behind the button.
    "2026-12-21T00:00:00Z".clone_into(&mut views[3].updated_at);
    let again = pb::ListSessionTreeRequest { shown_floor: tree.shown_floor.clone(), ..by_activity() };
    let next = built(&views, &[], &again);
    assert_eq!((open_ids(&next)[0], next.rows_above, next.remaining), ("s03", 11, 9));
    assert!(next.shown_floor <= tree.shown_floor);
    let more = pb::ListSessionTreeRequest { shown_rows: 10, shown_floor: next.shown_floor, ..by_activity() };
    assert_eq!(built(&views, &[], &more).remaining, 0);
}

#[test]
fn name_orders_as_people_do_and_pages_by_it() {
    let names = ["Item 10", "item 9", "Éclair", "eel", "Đa dạng", "data 007", "data 7b", "Zoo", "Item 100"];
    let tree = built(&titled(&names), &[], &by_name());
    assert_eq!(titles(&tree), ["Đa dạng", "data 007", "data 7b", "Éclair", "eel", "item 9", "Item 10", "Item 100", "Zoo"]);
    // Equal names stand newest created first; a shorter one before a longer one that begins with it.
    let tree = built(&titled(&["ab", "a", "a"]), &[], &by_name());
    assert_eq!(open_ids(&tree), ["s02", "s01", "s00"]);
    let many: Vec<String> = (0..25).map(|n| format!("task {n}")).collect();
    let views = titled(&many.iter().map(String::as_str).collect::<Vec<_>>());
    let first = built(&views, &[], &by_name());
    assert_eq!((titles(&first)[9], first.remaining), ("task 9", 15));
    let more = pb::ListSessionTreeRequest { shown_rows: 10, shown_floor: first.shown_floor, ..by_name() };
    let next = built(&views, &[], &more);
    assert_eq!((titles(&next)[19], next.remaining), ("task 19", 5));
}

#[test]
fn a_floor_of_the_longest_title_is_one_the_host_takes_back() {
    let long = "x".repeat(500);
    let mut views = titled(&[&long]);
    "0f8fad5b-d9cb-469f-a165-70867728950e".clone_into(&mut views[0].session_id);
    let floor = built(&views, &[], &by_name()).shown_floor;
    assert!(floor.len() <= 256, "{}", floor.len());
}

#[test]
fn the_activity_filter_lets_through_what_is_recent_at_work_or_pinned_and_counts_only_that() {
    let mut views = aged(30);
    for view in views.iter_mut().take(15) {
        "2026-12-01T00:00:00Z".clone_into(&mut view.updated_at);
    }
    for view in views.iter_mut().skip(15) {
        "2026-12-24T00:00:00Z".clone_into(&mut view.updated_at);
    }
    "running".clone_into(&mut views[2].state);
    let week = pb::ListSessionTreeRequest { active_within_days: 7, ..pinning(&["s04"]) };
    let tree = built(&views, &[], &week);
    // Fifteen are recent: ten above, five behind the button; the running and the pinned old ones below.
    assert_eq!((tree.rows_above, tree.remaining), (10, 5));
    assert_eq!(open_ids(&tree)[10..], ["s04", "s02"]);
    let day = pb::ListSessionTreeRequest { active_within_days: 1, ..Default::default() };
    let tree = built(&views, &[], &day);
    assert_eq!((open_ids(&tree), tree.remaining), (vec!["s02"], 0));
    // A moment the client names, as for "Today", and it wins over the days.
    let since: jiff::Timestamp = "2026-12-23T17:00:00Z".parse().unwrap();
    let today = pb::ListSessionTreeRequest { active_since_unix_ms: since.as_millisecond(), active_within_days: 1, ..Default::default() };
    assert_eq!(built(&views, &[], &today).remaining, 5);
    // A request the user has an open question in is at work; a failure alone is not.
    "vendor_exit".clone_into(&mut views[6].close_reason);
    let tree = built(&views, &[("s05", 1)], &day);
    assert_eq!(open_ids(&tree), ["s05", "s02"]);
    // A text filter searches all of it.
    let typed = pb::ListSessionTreeRequest { filtering: true, ..day };
    assert_eq!(built(&views, &[], &typed).open.len(), 30);
    assert_eq!(built(&views, &[], &pb::ListSessionTreeRequest::default()).remaining + 10, 29, "no filter counts all");
}

#[test]
fn a_text_filter_keeps_the_chosen_order_and_an_unknown_sort_is_the_default() {
    let views = titled(&["b", "a", "c"]);
    let typed = pb::ListSessionTreeRequest { filtering: true, ..by_name() };
    assert_eq!(titles(&built(&views, &[], &typed)), ["a", "b", "c"]);
    let unknown = pb::ListSessionTreeRequest { sort: 99.into(), ..Default::default() };
    assert_eq!(titles(&built(&views, &[], &unknown)), ["c", "a", "b"]);
}

#[test]
fn the_session_to_open_on_is_the_same_under_every_view() {
    assert_eq!(NOW.parse::<jiff::Timestamp>().unwrap(), now());
    let mut views = titled(&["z", "a", "m"]);
    "2026-12-01T00:00:00Z".clone_into(&mut views[2].updated_at);
    "ready".clone_into(&mut views[0].state);
    let day = pb::ListSessionTreeRequest { active_within_days: 1, ..by_name() };
    for request in [pb::ListSessionTreeRequest::default(), by_activity(), by_name(), day] {
        assert_eq!(built(&views, &[], &request).start, ("s02".to_owned(), false));
        assert_eq!(built(&views, &[("s00", 1)], &request).start, ("s00".to_owned(), true));
    }
}
