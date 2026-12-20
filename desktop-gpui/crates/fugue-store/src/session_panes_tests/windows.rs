//! Several windows on one store (FUG-430): the link follows the union of what the windows show, a session two windows show
//! has one pane, a window that would push the union over the cap is refused whole, and a released window stops counting.
//! Run on the GPUI test context.

use fugue_hostlink::MAX_FOLLOWED;

use crate::shown_union::WindowKey;
use gpui::TestAppContext;

use super::{follows, ids, linked, pane_ids, Linked};

fn w(n: u64) -> WindowKey {
    WindowKey::new(n)
}

fn show_for(l: &Linked, window: WindowKey, of: &[&str], cx: &mut TestAppContext) -> bool {
    let set = ids(of);
    cx.update(|cx| l.store.update(cx, |s, cx| s.show_sessions(window, &set, cx))).is_ok()
}

fn refused_for(l: &Linked, window: WindowKey, cx: &mut TestAppContext) -> Option<usize> {
    cx.update(|cx| l.store.read(cx).follow_refused(window).map(|r| r.max))
}

#[gpui::test]
fn the_link_follows_the_union_and_a_session_both_windows_show_has_one_pane(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    assert!(show_for(&l, w(1), &["a", "b"], cx));
    assert!(show_for(&l, w(2), &["b", "c"], cx));
    assert_eq!(follows(&mut l), [ids(&["a", "b"]), ids(&["a", "b", "c"])]);
    assert_eq!(pane_ids(&l, cx), ids(&["a", "b", "c"]));
    let (first, second) = cx.update(|cx| {
        let store = l.store.read(cx);
        (store.pane("b").map(|p| p.transcript.entity_id()), store.pane("b").map(|p| p.composer.entity_id()))
    });
    assert!(first.is_some() && second.is_some());
    // The pane is the same entity however often it is asked for: nothing made a second one for window 2.
    assert_eq!(cx.update(|cx| l.store.read(cx).pane("b").map(|p| p.transcript.entity_id())), first);
}

#[gpui::test]
fn a_session_stays_followed_until_the_last_window_stops_showing_it(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show_for(&l, w(1), &["a", "b"], cx);
    show_for(&l, w(2), &["b"], cx);
    follows(&mut l);
    show_for(&l, w(1), &["a"], cx);
    assert!(follows(&mut l).is_empty(), "window 2 still shows b");
    assert_eq!(pane_ids(&l, cx), ids(&["a", "b"]));
    show_for(&l, w(2), &[], cx);
    assert_eq!(follows(&mut l), [ids(&["a"])]);
    assert_eq!(pane_ids(&l, cx), ids(&["a"]));
}

#[gpui::test]
fn a_window_that_would_pass_the_cap_for_the_whole_app_is_refused_and_the_other_is_untouched(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show_for(&l, w(1), &["a", "b", "c", "d"], cx);
    show_for(&l, w(2), &["e", "f"], cx);
    follows(&mut l);
    assert!(!show_for(&l, w(2), &["e", "f", "g"], cx));
    assert!(follows(&mut l).is_empty(), "nothing partial reaches the link");
    assert_eq!(pane_ids(&l, cx).len(), MAX_FOLLOWED);
    assert_eq!(refused_for(&l, w(2), cx), Some(MAX_FOLLOWED), "the window that asked gets the banner");
    assert_eq!(refused_for(&l, w(1), cx), None, "the other window does not");
    // A set that fits clears it.
    assert!(show_for(&l, w(2), &["e"], cx));
    assert_eq!(refused_for(&l, w(2), cx), None);
}

#[gpui::test]
fn a_released_window_frees_its_share_of_the_cap(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    show_for(&l, w(1), &["a", "b", "c", "d", "e", "f"], cx);
    assert!(!show_for(&l, w(2), &["z"], cx));
    follows(&mut l);
    cx.update(|cx| l.store.update(cx, |s, cx| s.release_window(w(1), cx)));
    assert_eq!(follows(&mut l), [Vec::<String>::new()]);
    assert!(show_for(&l, w(2), &["z"], cx));
    assert_eq!(pane_ids(&l, cx), ids(&["z"]));
}

#[gpui::test]
fn a_dropped_window_state_releases_its_sessions(cx: &mut TestAppContext) {
    let mut l = linked(cx);
    let window = gpui::AppContext::new(cx, |cx| crate::window_state::WindowState::new(crate::layout::WINDOW_IDS[1], l.store.clone(), cx));
    let key = cx.update(|cx| window.read(cx).key());
    assert!(show_for(&l, key, &["a"], cx));
    follows(&mut l);
    drop(window);
    cx.update(|_| {});
    cx.run_until_parked();
    assert_eq!(follows(&mut l), [Vec::<String>::new()]);
    assert!(pane_ids(&l, cx).is_empty());
}
