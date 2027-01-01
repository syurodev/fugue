use super::*;

fn none() -> Modifiers {
    Modifiers::default()
}

fn model(rows: Vec<ListRow>) -> ListModel {
    let mut model = ListModel::default();
    model.set_rows(rows);
    model
}

fn flat(keys: &[&str]) -> Vec<ListRow> {
    keys.iter().map(|k| ListRow::item((*k).to_owned())).collect()
}

/// g1 { a, note, b }, g2 { dir (open) { child }, c }
fn mixed() -> Vec<ListRow> {
    vec![
        ListRow::group("g1", Some(true)),
        ListRow::item("a"),
        ListRow::item("note").unselectable(),
        ListRow::item("b"),
        ListRow::group("g2", Some(true)),
        ListRow::item("dir").expandable(true),
        ListRow::item("child").depth(1),
        ListRow::item("c"),
    ]
}

fn cursor(model: &ListModel) -> &str {
    model.cursor().map_or("", |c| c.as_ref())
}

fn press(model: &mut ListModel, key: ListKey) -> Vec<ListEvent> {
    model.press(key, 3, none())
}

fn walk(model: &mut ListModel, key: ListKey, times: usize) -> Vec<String> {
    (0..times)
        .map(|_| {
            press(model, key);
            cursor(model).to_owned()
        })
        .collect()
}

fn toggle(key: &str, expanded: bool) -> Vec<ListEvent> {
    vec![ListEvent::Toggle { key: key.to_owned().into(), expanded }]
}

#[test]
fn keys_map_to_moves_and_modified_ones_are_left_alone() {
    let plain = |k| ListKey::from_keystroke(k, none());
    assert_eq!(plain("j"), Some(ListKey::Down));
    assert_eq!(plain("k"), Some(ListKey::Up));
    assert_eq!(plain("down"), Some(ListKey::Down));
    assert_eq!(plain("space"), Some(ListKey::Activate));
    assert_eq!(plain("x"), None);
    let control = Modifiers { control: true, ..none() };
    for key in ["j", "k", "up", "down", "home", "space", "left"] {
        assert_eq!(ListKey::from_keystroke(key, control), None, "{key}");
    }
    assert_eq!(ListKey::from_keystroke("enter", control), Some(ListKey::Activate));
}

#[test]
fn down_and_up_skip_unselectable_rows_and_stop_at_the_ends() {
    let mut m = model(mixed());
    assert_eq!(walk(&mut m, ListKey::Down, 9), ["g1", "a", "b", "g2", "dir", "child", "c", "c", "c"]);
    assert_eq!(walk(&mut m, ListKey::Up, 8), ["child", "dir", "g2", "b", "a", "g1", "g1", "g1"]);
}

#[test]
fn a_move_says_so_and_a_move_nowhere_says_nothing() {
    let mut m = model(flat(&["a", "b"]));
    assert_eq!(press(&mut m, ListKey::Down), vec![ListEvent::Select("a".into())]);
    assert_eq!(press(&mut m, ListKey::Up), Vec::new());
}

#[test]
fn home_end_and_pages() {
    let mut m = model(flat(&["a", "b", "c", "d", "e", "f", "g", "h"]));
    assert_eq!(walk(&mut m, ListKey::PageDown, 4), ["a", "d", "g", "h"]);
    assert_eq!(walk(&mut m, ListKey::PageUp, 3), ["e", "b", "a"]);
    assert_eq!(walk(&mut m, ListKey::End, 1), ["h"]);
    assert_eq!(walk(&mut m, ListKey::Home, 1), ["a"]);
}

#[test]
fn an_empty_list_takes_every_key() {
    let mut m = model(Vec::new());
    for key in [ListKey::Up, ListKey::Down, ListKey::End, ListKey::Left, ListKey::Activate] {
        assert!(press(&mut m, key).is_empty());
    }
}

#[test]
fn left_folds_then_goes_to_the_parent() {
    let mut m = model(mixed());
    m.set_selected(Some("child".into()));
    press(&mut m, ListKey::Left);
    assert_eq!(cursor(&m), "dir");
    assert_eq!(press(&mut m, ListKey::Left), toggle("dir", false));
    assert_eq!(cursor(&m), "dir", "the caller folds; the list only asks");
    m.set_selected(Some("b".into()));
    press(&mut m, ListKey::Left);
    assert_eq!(cursor(&m), "g1");
    assert_eq!(press(&mut m, ListKey::Left), toggle("g1", false));
}

#[test]
fn right_unfolds_then_goes_to_the_first_child() {
    let mut m = model(vec![ListRow::item("closed").expandable(false), ListRow::item("open").expandable(true)]);
    press(&mut m, ListKey::Home);
    assert_eq!(press(&mut m, ListKey::Right), toggle("closed", true));
    press(&mut m, ListKey::Down);
    assert!(press(&mut m, ListKey::Right).is_empty(), "open with no children");
    let mut m = model(mixed());
    m.set_selected(Some("g2".into()));
    press(&mut m, ListKey::Right);
    assert_eq!(cursor(&m), "dir");
    press(&mut m, ListKey::Right);
    assert_eq!(cursor(&m), "child");
    assert!(press(&mut m, ListKey::Right).is_empty());
}

#[test]
fn enter_activates_an_item_with_its_modifiers_and_folds_a_header() {
    let mut m = model(mixed());
    m.set_selected(Some("a".into()));
    let held = Modifiers { control: true, ..none() };
    assert_eq!(m.press(ListKey::Activate, 1, held), vec![ListEvent::Activate { key: "a".into(), modifiers: held }]);
    m.set_selected(Some("g1".into()));
    assert_eq!(press(&mut m, ListKey::Activate), toggle("g1", false));
}

#[test]
fn a_click_moves_the_cursor_and_acts_unless_the_row_is_unselectable() {
    let mut m = model(mixed());
    let events = m.click("b", none());
    assert_eq!(events, vec![ListEvent::Select("b".into()), ListEvent::Activate { key: "b".into(), modifiers: none() }]);
    assert_eq!(m.click("b", none()).len(), 1, "no second select");
    assert!(m.click("note", none()).is_empty());
    m.set_selected(Some("note".into()));
    assert_eq!(cursor(&m), "b", "the cursor does not stand on an unselectable row");
    assert_eq!(cursor(&m), "b");
    assert_eq!(m.click("g2", none())[1], toggle("g2", false)[0]);
}

#[test]
fn the_chevron_toggles_only_a_row_that_folds() {
    let m = model(mixed());
    assert_eq!(m.toggle("dir"), Some(toggle("dir", false)[0].clone()));
    assert_eq!(m.toggle("a"), None);
    assert_eq!(m.toggle("gone"), None);
}

#[test]
fn cursor_and_selection_stay_on_their_key_when_rows_reorder() {
    let mut m = model(flat(&["a", "b", "c"]));
    m.set_selected(Some("b".into()));
    m.set_rows(flat(&["c", "a", "x", "b"]));
    assert_eq!(cursor(&m), "b");
    assert_eq!(m.selected().map(AsRef::as_ref), Some("b"));
}

#[test]
fn a_removed_row_leaves_the_cursor_on_the_nearest_one() {
    let mut m = model(flat(&["a", "b", "c", "d"]));
    m.set_selected(Some("b".into()));
    m.set_rows(flat(&["a", "c", "d"]));
    assert_eq!(cursor(&m), "c", "the next one first");
    m.set_rows(flat(&["a"]));
    assert_eq!(cursor(&m), "a");
    m.set_rows(flat(&["y", "z"]));
    assert_eq!(cursor(&m), "y", "nothing left: the same place");
    m.set_rows(Vec::new());
    assert_eq!(cursor(&m), "");
}

#[test]
fn folding_around_the_cursor_moves_it_to_what_folded() {
    let mut m = model(mixed());
    m.set_selected(Some("a".into()));
    let mut folded = mixed();
    folded.splice(0..4, [ListRow::group("g1", Some(false))]);
    m.set_rows(folded);
    assert_eq!(cursor(&m), "g1");
    assert_eq!(m.selected().map(AsRef::as_ref), Some("a"), "the selection is the caller's and is kept");

    let mut m = model(mixed());
    m.set_selected(Some("child".into()));
    let mut folded = mixed();
    folded[5] = ListRow::item("dir").expandable(false);
    folded.remove(6);
    m.set_rows(folded);
    assert_eq!(cursor(&m), "dir");
}

#[test]
fn a_splice_is_the_one_range_that_differs() {
    let mut m = model(flat(&["a", "d"]));
    assert_eq!(m.set_rows(flat(&["a", "b", "c", "d"])), Some(Splice { old: 1..1, new_len: 2 }));
    assert_eq!(m.set_rows(flat(&["a", "d"])), Some(Splice { old: 1..3, new_len: 0 }));
    assert_eq!(m.set_rows(flat(&["a", "d"])), None);
    assert_eq!(m.set_rows(vec![ListRow::item("a"), ListRow::item("d").depth(1)]), None, "same keys");
    assert_eq!(m.rows().get(1).map(|r| r.depth), Some(1), "but the new row is taken");
    assert_eq!(m.set_rows(flat(&["x", "a", "d"])), Some(Splice { old: 0..0, new_len: 1 }));
}

#[test]
fn groups_and_parents() {
    let rows = model(mixed()).rows();
    assert_eq!(rows.group_of(0), Some(0));
    assert_eq!(rows.group_of(3), Some(0));
    assert_eq!(rows.group_of(6), Some(4));
    assert_eq!(rows.next_group(0), Some(4));
    assert_eq!(rows.next_group(4), None);
    assert_eq!(rows.parent(6), Some(5));
    assert_eq!(rows.parent(5), Some(4));
    assert_eq!(rows.parent(4), None);
    assert!(rows.has_expandable_items());
    let grouped = model(vec![ListRow::group("g", Some(true)), ListRow::item("a")]).rows();
    assert!(!grouped.has_expandable_items(), "a folding header alone needs no spacer");
    assert_eq!(model(flat(&["a"])).rows().group_of(0), None);
}

#[test]
fn pointing_at_a_row_moves_the_cursor_only_where_it_can_stand() {
    let mut model = model(vec![ListRow::item("a"), ListRow::item("note").unselectable(), ListRow::item("b")]);
    assert_eq!(model.point_at("b"), vec![ListEvent::Select("b".into())]);
    assert_eq!(cursor(&model), "b");
    // The row it is on already: nothing to say.
    assert_eq!(model.point_at("b"), vec![]);
    assert_eq!(model.point_at("note"), vec![]);
    assert_eq!(model.point_at("gone"), vec![]);
    assert_eq!(cursor(&model), "b");
}
