use super::*;

fn model(keys: &[&str]) -> ListModel {
    let mut model = ListModel::default();
    model.set_rows(rows(keys));
    model
}

fn rows(keys: &[&str]) -> Vec<ListRow> {
    keys.iter().map(|k| ListRow::item((*k).to_owned())).collect()
}

/// Scrolls a list of `before` to `(ix, offset)`, swaps in `after` as the view does, and says where the top is then.
fn top_after(before: &[&str], ix: usize, offset: f32, after: &[&str]) -> (usize, Pixels) {
    let mut model = model(before);
    let list = ListState::new(before.len(), ListAlignment::Top, px(0.0));
    list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(offset) });
    let (top, old) = (list.logical_scroll_top(), model.rows());
    if let Some(splice) = model.set_rows(rows(after)) {
        list.splice(splice.old, splice.new_len);
    }
    keep_top(&list, top, &old, &model.rows());
    let top = list.logical_scroll_top();
    (top.item_ix, top.offset_in_item)
}

#[test]
fn rows_added_or_removed_above_do_not_move_the_row_at_the_top() {
    assert_eq!(top_after(&["a", "b", "c"], 1, 5.0, &["x", "y", "a", "b", "c"]), (3, px(5.0)));
    assert_eq!(top_after(&["a", "b", "c"], 2, 5.0, &["c"]), (0, px(5.0)));
    // A change at both ends replaces the whole range; the key still finds the row.
    assert_eq!(top_after(&["a", "b", "c"], 1, 5.0, &["c", "b", "a"]), (1, px(5.0)));
}

#[test]
fn a_list_at_its_top_stays_there() {
    assert_eq!(top_after(&["a", "b"], 0, 0.0, &["x", "a", "b"]), (0, px(0.0)));
}

#[test]
fn a_removed_top_row_gives_its_place_to_the_next_that_remains() {
    assert_eq!(top_after(&["a", "b", "c", "d"], 1, 5.0, &["a", "d"]), (1, px(0.0)));
}
