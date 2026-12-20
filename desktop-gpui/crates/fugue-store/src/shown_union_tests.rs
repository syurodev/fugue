use super::*;

fn ids(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn the_union_has_each_session_once_and_counts_its_holders() {
    let mut u = ShownUnion::default();
    u.set(WindowKey::new(1), &ids(&["a", "b"])).unwrap();
    u.set(WindowKey::new(2), &ids(&["b", "c"])).unwrap();
    assert_eq!(u.union(), ids(&["a", "b", "c"]));
    assert_eq!((u.holders("a"), u.holders("b"), u.holders("c"), u.holders("z")), (1, 2, 1, 0));
}

#[test]
fn a_session_stays_followed_while_any_window_shows_it() {
    let mut u = ShownUnion::default();
    u.set(WindowKey::new(1), &ids(&["a", "b"])).unwrap();
    u.set(WindowKey::new(2), &ids(&["b"])).unwrap();
    u.set(WindowKey::new(1), &ids(&["a"])).unwrap();
    assert_eq!(u.union(), ids(&["a", "b"]));
    u.release(WindowKey::new(2));
    assert_eq!(u.union(), ids(&["a"]));
    u.release(WindowKey::new(1));
    assert!(u.union().is_empty());
}

#[test]
fn a_change_that_pushes_the_union_over_the_cap_is_refused_whole() {
    let mut u = ShownUnion::default();
    u.set(WindowKey::new(1), &ids(&["a", "b", "c", "d"])).unwrap();
    u.set(WindowKey::new(2), &ids(&["e", "f"])).unwrap();
    let refused = u.set(WindowKey::new(2), &ids(&["e", "f", "g"])).unwrap_err();
    assert_eq!((refused.requested, refused.max), (7, MAX_FOLLOWED));
    assert_eq!(u.of(WindowKey::new(2)), ids(&["e", "f"]).as_slice(), "nothing partial happened");
    assert_eq!(u.union().len(), 6);
}

#[test]
fn sessions_both_windows_show_count_once_against_the_cap() {
    let mut u = ShownUnion::default();
    let six = ids(&["a", "b", "c", "d", "e", "f"]);
    u.set(WindowKey::new(1), &six).unwrap();
    assert!(u.set(WindowKey::new(2), &six).is_ok(), "the same six in a second window is still six");
    assert!(u.set(WindowKey::new(2), &ids(&["a", "z"])).is_err());
    assert!(u.set(WindowKey::new(1), &ids(&["a"])).is_ok(), "freeing room in one window");
    assert!(u.set(WindowKey::new(2), &ids(&["a", "z", "y", "x", "w", "v"])).is_ok());
}

#[test]
fn empty_ids_and_repeats_are_ignored_and_a_window_can_shrink_below_the_cap_again() {
    let mut u = ShownUnion::default();
    u.set(WindowKey::new(1), &ids(&["", "a", "a"])).unwrap();
    assert_eq!(u.union(), ids(&["a"]));
    u.set(WindowKey::new(1), &[]).unwrap();
    assert!(u.union().is_empty());
}
