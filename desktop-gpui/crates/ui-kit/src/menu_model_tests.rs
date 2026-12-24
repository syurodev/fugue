use super::*;

#[test]
fn a_menu_opens_at_the_point_and_never_leaves_the_window() {
    let view = (800.0, 600.0);
    assert_eq!(place((100.0, 100.0), (260.0, 200.0), view, 8.0), ((100.0, 100.0), 200.0));
    // No room to the right or below: it grows the other way from the point.
    assert_eq!(place((700.0, 550.0), (260.0, 200.0), view, 8.0), ((440.0, 350.0), 200.0));
    // No room either way: held inside.
    assert_eq!(place((100.0, 100.0), (260.0, 560.0), view, 8.0), ((100.0, 32.0), 560.0));
    let ((x, y), height) = place((799.0, 599.0), (260.0, 900.0), view, 8.0);
    assert_eq!((y, height), (8.0, 584.0));
    assert!(x + 260.0 <= 792.0);
}

#[test]
fn the_arrows_wrap_and_pass_over_what_cannot_be_picked() {
    let rows = [false, true, false, true, false];
    assert_eq!(step(&rows, None, Step::Next), Some(1));
    assert_eq!(step(&rows, Some(1), Step::Next), Some(3));
    assert_eq!(step(&rows, Some(3), Step::Next), Some(1));
    assert_eq!(step(&rows, Some(1), Step::Previous), Some(3));
    assert_eq!(step(&rows, None, Step::Previous), Some(3));
    assert_eq!(step(&rows, Some(3), Step::First), Some(1));
    assert_eq!(step(&rows, Some(1), Step::Last), Some(3));
    assert_eq!(step(&[false, false], Some(0), Step::Next), None);
    assert_eq!(step(&[], None, Step::Next), None);
}

#[test]
fn a_disabled_row_is_taller_to_say_why() {
    let entries = [MenuItem::new("a", "A").into(), MenuEntry::Separator, MenuItem::new("b", "B").disabled("Not now").into()];
    assert_eq!(menu_height(&entries), 2.0 * PANEL_PAD + ROW_H + SEPARATOR_H + PANEL_ROW2_H);
    assert!(entries[0].pickable() && !entries[1].pickable() && !entries[2].pickable());
}
