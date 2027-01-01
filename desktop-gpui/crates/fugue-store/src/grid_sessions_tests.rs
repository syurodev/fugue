//! Session slots: Session repeats, a session is in at most one slot, and the sidebar's placement rules.

use super::super::tests::{check, custom, kinds, split};
use super::super::*;
use crate::grid_types::{DropZone, Placed, SessionOpening};

fn with_sessions(names: &[&str]) -> GridModel {
    let mut grid = GridModel::new();
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            assert!(matches!(grid.place_session(name, SessionOpening::Beside), Placed::Opened(_)));
        } else {
            assert_eq!(grid.place_session(name, SessionOpening::Plain), Placed::Replaced(grid.active()));
        }
        check(&grid);
    }
    grid
}

#[test]
fn grid_sessions_the_session_repeats_and_other_modules_stay_unique() {
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    assert_eq!(grid.open_kind(second, SlotKind::Session), Opened::Opened(second));
    check(&grid);
    assert_eq!(kinds(&grid), vec![SlotKind::Session, SlotKind::Session]);
    // Opening Session in a Session slot focuses it, and an Empty slot made later may be Session too.
    assert_eq!(grid.open_kind(second, SlotKind::Session), Opened::Focused(second));
    let third = split(&mut grid, second, Split::Right);
    assert_eq!(grid.open_kind(third, SlotKind::Session), Opened::Opened(third));
    check(&grid);
    // Inbox stays one entity.
    let mut grid = custom();
    let empty = grid.slots()[2].id;
    let inbox = grid.slots()[1].id;
    assert_eq!(grid.open_kind(empty, SlotKind::Inbox), Opened::Focused(inbox));
    check(&grid);
}

#[test]
fn grid_sessions_a_shown_session_is_focused_not_shown_twice() {
    let mut grid = with_sessions(&["a", "b"]);
    let [sa, sb] = [0, 1].map(|i| grid.slots()[i].id);
    assert_eq!(grid.slot_showing("a"), Some(sa));
    assert_eq!(grid.active(), sb);
    assert_eq!(grid.place_session("a", SessionOpening::Plain), Placed::Focused(sa));
    assert_eq!(grid.active(), sa);
    assert_eq!(grid.place_session("b", SessionOpening::Beside), Placed::Focused(sb));
    check(&grid);
    assert_eq!(grid.shown_sessions(), vec!["a".to_owned(), "b".to_owned()]);
    // `set_session` refuses a session another slot shows, and a slot that is not a Session slot.
    assert!(!grid.set_session(sa, "b"));
    assert!(!grid.set_session(sa, ""));
    let inbox = split(&mut grid, sb, Split::Right);
    assert_eq!(grid.open_kind(inbox, SlotKind::Inbox), Opened::Opened(inbox));
    assert!(!grid.set_session(inbox, "c"));
    check(&grid);
}

#[test]
fn grid_sessions_a_plain_click_replaces_the_active_session_slots_session() {
    let mut grid = with_sessions(&["a", "b"]);
    let sb = grid.active();
    assert_eq!(grid.place_session("c", SessionOpening::Plain), Placed::Replaced(sb));
    check(&grid);
    assert_eq!(grid.shown_sessions(), vec!["a".to_owned(), "c".to_owned()]);
    assert_eq!(grid.slot_showing("b"), None);
    assert_eq!(grid.slots().len(), 2);
}

#[test]
fn grid_sessions_a_plain_click_from_another_module_opens_beside_then_replaces() {
    // Inbox active, an Empty slot exists: the Empty slot takes it.
    let mut grid = custom();
    let inbox = grid.slots()[1].id;
    let empty = grid.slots()[2].id;
    assert!(grid.focus(inbox));
    assert_eq!(grid.place_session("x", SessionOpening::Plain), Placed::Opened(empty));
    check(&grid);
    assert_eq!(grid.session_in(empty), Some("x"));
    assert_eq!(grid.active(), empty);

    // No Empty slot, room to split: split to the right of the active slot.
    let mut grid = GridModel::new();
    let session = grid.active();
    let right = split(&mut grid, session, Split::Right);
    assert_eq!(grid.open_kind(right, SlotKind::Inbox), Opened::Opened(right));
    let Placed::Opened(made) = grid.place_session("x", SessionOpening::Plain) else { panic!("not opened") };
    check(&grid);
    assert_eq!(grid.position(made), Some((2, 0)));
    assert_eq!(grid.session_in(made), Some("x"));
}

#[test]
fn grid_sessions_the_last_resort_replaces_the_active_slot() {
    // 3 columns x 2 rows, every slot a module or a Session: nothing is Empty and nothing can split.
    let mut grid = GridModel::new();
    grid.apply_preset(Preset::TwoByTwo);
    let last = grid.slots()[3].id;
    let right = split(&mut grid, last, Split::Right);
    split(&mut grid, right, Split::Down);
    let ids: Vec<SlotId> = grid.slots().iter().map(|s| s.id).collect();
    let modules = [SlotKind::Accounts, SlotKind::Inbox, SlotKind::Vault];
    for (i, id) in ids.iter().enumerate() {
        grid.open_kind(*id, modules.get(i).copied().unwrap_or(SlotKind::Session));
    }
    check(&grid);
    assert_eq!(grid.slots().len(), 6);
    let inbox = ids[1];
    assert!(grid.focus(inbox));
    assert_eq!(grid.place_session("z", SessionOpening::Plain), Placed::Opened(inbox));
    check(&grid);
    assert_eq!(grid.session_in(inbox), Some("z"));
    assert_eq!(grid.slot(inbox).map(|s| s.kind), Some(SlotKind::Session));
    assert!(!grid.is_open(SlotKind::Inbox));
}

#[test]
fn grid_sessions_beside_uses_an_empty_slot_or_a_split_and_is_refused_at_the_limits() {
    let mut grid = with_sessions(&["a"]);
    let a = grid.active();
    let Placed::Opened(b) = grid.place_session("b", SessionOpening::Beside) else { panic!("not opened") };
    assert_eq!(grid.position(b), Some((1, 0)));
    assert_eq!(grid.session_in(a), Some("a"));
    assert_eq!(grid.active(), b);
    // An existing Empty slot comes first.
    let empty = split(&mut grid, b, Split::Down);
    assert!(grid.focus(a));
    assert_eq!(grid.place_session("c", SessionOpening::Beside), Placed::Opened(empty));
    check(&grid);
    // Three columns and an active slot that cannot split right: refused, nothing changes.
    let mut grid = with_sessions(&["a", "b", "c"]);
    assert_eq!(grid.slots().len(), 3);
    let before = grid.clone();
    assert_eq!(grid.place_session("d", SessionOpening::Beside), Placed::Refused);
    assert_eq!(grid, before);
}

#[test]
fn grid_sessions_closing_a_slot_unshows_its_session() {
    let mut grid = with_sessions(&["a", "b", "c"]);
    let b = grid.slot_showing("b").unwrap_or(grid.active());
    assert!(grid.close(b));
    check(&grid);
    assert_eq!(grid.shown_sessions(), vec!["a".to_owned(), "c".to_owned()]);
    // The last slot closing empties it and its session goes too.
    let mut grid = with_sessions(&["a"]);
    let only = grid.active();
    assert!(grid.close(only));
    check(&grid);
    assert!(grid.shown_sessions().is_empty());
    // A session can be shown again afterwards.
    assert!(matches!(grid.place_session("a", SessionOpening::Plain), Placed::Opened(_)));
    check(&grid);
}

#[test]
fn grid_sessions_moves_drops_and_presets_keep_each_session_with_its_slot() {
    let mut grid = with_sessions(&["a", "b", "c"]);
    let [a, b, c] = ["a", "b", "c"].map(|s| grid.slot_showing(s).unwrap_or(grid.active()));
    assert!(grid.move_slot(a, Direction::Right));
    check(&grid);
    assert_eq!(grid.slot_showing("a"), Some(a));
    assert_eq!(grid.shown_sessions(), vec!["b".to_owned(), "a".to_owned(), "c".to_owned()]);
    assert!(grid.make_main(c));
    check(&grid);
    assert_eq!(grid.session_in(c), Some("c"));
    assert!(grid.drop_slot(b, c, DropZone::Center));
    check(&grid);
    assert_eq!(grid.session_in(b), Some("b"));
    grid.apply_preset(Preset::TwoByTwo);
    check(&grid);
    assert_eq!(grid.shown_sessions().len(), 3);
    // Fewer cells than sessions: the active slot keeps its session, the others in reading order are closed.
    assert!(grid.focus(c));
    grid.apply_preset(Preset::OneUp);
    check(&grid);
    assert_eq!(grid.shown_sessions(), vec!["c".to_owned()]);
}

#[test]
fn grid_sessions_a_draft_slot_is_the_active_session_slot_or_one_beside() {
    let mut grid = with_sessions(&["a"]);
    let a = grid.active();
    assert_eq!(grid.session_slot_for_draft(), a);
    check(&grid);
    assert_eq!(grid.session_in(a), None, "the draft takes the slot's place, so its old session is not shown");

    // The active slot is the Inbox: a Session slot is made beside it.
    let mut grid = GridModel::new();
    let first = grid.active();
    assert_eq!(grid.open_kind(first, SlotKind::Inbox), Opened::Opened(first));
    let slot = grid.session_slot_for_draft();
    check(&grid);
    assert_ne!(slot, first);
    assert_eq!(grid.slot(slot).map(|s| s.kind), Some(SlotKind::Session));
    assert_eq!(grid.active(), slot);
    assert!(grid.set_session(slot, "new"));
    check(&grid);
}

#[test]
fn grid_sessions_an_empty_id_is_refused() {
    let mut grid = GridModel::new();
    assert_eq!(grid.place_session("", SessionOpening::Plain), Placed::Refused);
    check(&grid);
}

#[test]
fn grid_sessions_a_quiet_placement_keeps_the_active_slot() {
    let mut grid = with_sessions(&["a"]);
    let a = grid.active();
    let Placed::Opened(b) = grid.place_session_quietly("b", SessionOpening::Beside) else { panic!("not opened") };
    check(&grid);
    assert_ne!(b, a);
    assert_eq!(grid.session_in(b), Some("b"));
    assert_eq!(grid.active(), a, "the user stays where they were");
    assert_eq!(grid.active_session(), Some("a"));
    // A session that is shown stays where it is, and the active slot stays too.
    assert_eq!(grid.place_session_quietly("b", SessionOpening::Beside), Placed::Focused(b));
    assert_eq!(grid.active(), a);
    // Refused at the limits: nothing changes.
    let mut full = with_sessions(&["a", "b", "c"]);
    let before = full.clone();
    assert_eq!(full.place_session_quietly("d", SessionOpening::Beside), Placed::Refused);
    assert_eq!(full, before);
    // A maximized grid stays maximized on the active slot.
    let mut grid = with_sessions(&["a", "b"]);
    let b = grid.active();
    assert!(grid.toggle_maximize(b));
    grid.place_session_quietly("c", SessionOpening::Beside);
    check(&grid);
    assert_eq!(grid.active(), b);
}

#[test]
fn grid_sessions_a_quiet_placement_does_not_take_an_empty_active_slot() {
    // The active slot is Empty and the only Empty one: the session goes to a split beside it.
    let mut grid = GridModel::new();
    let first = grid.active();
    let empty = split(&mut grid, first, Split::Right);
    assert_eq!(grid.open_kind(first, SlotKind::Inbox), Opened::Opened(first));
    assert!(grid.focus(empty));
    let Placed::Opened(made) = grid.place_session_quietly("n", SessionOpening::Beside) else { panic!("not opened") };
    check(&grid);
    assert_ne!(made, empty);
    assert_eq!(grid.slot(empty).map(|s| s.kind), Some(SlotKind::Empty));
    assert_eq!(grid.active(), empty);
    // Another Empty slot is preferred over a split.
    let mut grid = GridModel::new();
    let first = grid.active();
    let second = split(&mut grid, first, Split::Right);
    let third = split(&mut grid, second, Split::Right);
    assert_eq!(grid.open_kind(first, SlotKind::Inbox), Opened::Opened(first));
    assert!(grid.focus(second));
    assert_eq!(grid.place_session_quietly("n", SessionOpening::Beside), Placed::Opened(third));
    assert_eq!(grid.active(), second);
    check(&grid);
}

#[test]
fn grid_sessions_a_slot_returns_to_the_session_it_left() {
    let mut grid = with_sessions(&["a"]);
    let slot = grid.active();
    for kind in [SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault] {
        assert_eq!(grid.open_kind(slot, kind), Opened::Opened(slot));
        check(&grid);
        assert!(grid.shown_sessions().is_empty(), "a session is followed while no slot shows it");
    }
    assert_eq!(grid.open_kind(slot, SlotKind::Session), Opened::Opened(slot));
    check(&grid);
    assert_eq!(grid.session_in(slot), Some("a"));
    // It returns to the last one it showed, not to the first.
    assert_eq!(grid.place_session("b", SessionOpening::Plain), Placed::Replaced(slot));
    grid.open_kind(slot, SlotKind::Inbox);
    grid.open_kind(slot, SlotKind::Session);
    assert_eq!(grid.session_in(slot), Some("b"));
    // A slot that showed none returns to none.
    grid.clear_session(slot);
    grid.open_kind(slot, SlotKind::Inbox);
    grid.open_kind(slot, SlotKind::Session);
    assert_eq!(grid.session_in(slot), None);
    check(&grid);
}

#[test]
fn grid_sessions_a_left_session_moves_with_its_slot() {
    let mut grid = with_sessions(&["a", "b"]);
    let [sa, sb] = [0, 1].map(|i| grid.slots()[i].id);
    grid.open_kind(sa, SlotKind::Inbox);
    assert!(grid.move_slot(sa, Direction::Right));
    grid.apply_preset(Preset::TwoByTwo);
    check(&grid);
    grid.open_kind(sa, SlotKind::Session);
    check(&grid);
    assert_eq!((grid.session_in(sa), grid.session_in(sb)), (Some("a"), Some("b")));
}

#[test]
fn grid_sessions_a_left_session_shown_elsewhere_is_not_shown_twice() {
    let mut grid = with_sessions(&["a"]);
    let slot = grid.active();
    grid.open_kind(slot, SlotKind::Inbox);
    let Placed::Opened(other) = grid.place_session("a", SessionOpening::Beside) else { panic!("not placed") };
    grid.open_kind(slot, SlotKind::Session);
    check(&grid);
    assert_eq!((grid.session_in(slot), grid.session_in(other)), (None, Some("a")));
}

#[test]
fn grid_sessions_a_closed_or_forgotten_session_does_not_come_back() {
    // The last slot stays as an Empty one with the same id.
    let mut grid = with_sessions(&["a"]);
    let slot = grid.active();
    grid.open_kind(slot, SlotKind::Inbox);
    assert!(grid.close(slot));
    check(&grid);
    grid.open_kind(slot, SlotKind::Session);
    assert_eq!(grid.session_in(slot), None);

    assert!(grid.set_session(slot, "a") && grid.close(slot));
    grid.open_kind(slot, SlotKind::Session);
    assert_eq!(grid.session_in(slot), None);

    assert!(grid.set_session(slot, "a"));
    grid.open_kind(slot, SlotKind::Inbox);
    grid.forget_session("a");
    grid.open_kind(slot, SlotKind::Session);
    assert_eq!(grid.session_in(slot), None);
    check(&grid);
}

#[test]
fn grid_sessions_another_session_placed_in_the_slot_replaces_the_left_one() {
    // A full grid, so the click takes the active slot itself.
    let mut grid = with_sessions(&["a"]);
    let slot = grid.active();
    for split in [Split::Down, Split::Right, Split::Right, Split::Down, Split::Down] {
        let at =
            if split == Split::Down { grid.slots().into_iter().find(|s| grid.can_split(s.id, split)).unwrap().id } else { grid.active() };
        let fresh = grid.split(at, split).unwrap();
        grid.open_kind(fresh, SlotKind::Session);
    }
    assert!(grid.focus(slot));
    grid.open_kind(slot, SlotKind::Inbox);
    assert_eq!(grid.place_session("z", SessionOpening::Plain), Placed::Opened(slot));
    check(&grid);
    grid.open_kind(slot, SlotKind::Inbox);
    grid.open_kind(slot, SlotKind::Session);
    assert_eq!(grid.session_in(slot), Some("z"));
}

#[test]
fn grid_sessions_the_recent_session_is_the_one_focused_last_under_any_focus() {
    let mut grid = with_sessions(&["a", "b"]);
    let (first, second) = (grid.slots()[0].id, grid.slots()[1].id);
    assert!(grid.focus(first));
    let other = split(&mut grid, second, Split::Down);
    grid.open_kind(other, SlotKind::Database);
    assert_eq!((grid.active_session(), grid.recent_session()), (None, Some("a")));
    assert!(grid.focus(second));
    assert!(grid.focus(other));
    assert_eq!(grid.recent_session(), Some("b"));
    assert!(grid.close(second));
    assert_eq!(grid.recent_session(), Some("a"));
}

#[test]
fn grid_sessions_the_first_slot_is_in_the_focus_order_before_any_focus() {
    let mut grid = GridModel::new();
    let first = grid.active();
    assert!(grid.set_session(first, "a"));
    let other = split(&mut grid, first, Split::Right);
    assert!(grid.focus(other));
    assert_eq!(grid.recent_session(), Some("a"));
}

#[test]
fn grid_sessions_a_session_left_for_another_module_is_still_the_recent_one() {
    let mut grid = GridModel::new();
    let slot = grid.active();
    assert!(grid.set_session(slot, "a"));
    grid.open_kind(slot, SlotKind::Inbox);
    assert_eq!((grid.active_session(), grid.recent_session()), (None, Some("a")));
}
