use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{App, Entity, SharedString, TestAppContext, VisualTestContext, Window};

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

/// What the list asked of its caller.
type Asked = Rc<RefCell<Vec<ListEvent>>>;
/// Whether each row drawn said the keyboard was on it.
type Marked = Rc<RefCell<HashMap<SharedString, bool>>>;

/// A list of `a`, `b`, `c` in a window.
struct Drawn {
    list: Entity<VirtualList>,
    asked: Asked,
    marked: Marked,
}

fn drawn(cx: &mut TestAppContext) -> (Drawn, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::apply(gpui_component::ThemeMode::Dark, cx);
    });
    let (asked, marked): (Asked, Marked) = Default::default();
    let (heard, seen) = (asked.clone(), marked.clone());
    let (list, cx) = cx.add_window_view(|window, cx| {
        let draw = move |state: &RowState, _: &mut Window, _: &mut App| {
            seen.borrow_mut().insert(state.row.key.clone(), state.cursor);
            div().child(state.row.key.clone()).into_any_element()
        };
        let mut list = VirtualList::new(draw, window, cx);
        list.set_rows(rows(&["a", "b", "c"]), cx);
        list
    });
    cx.update(|_, cx| cx.subscribe(&list, move |_, event: &ListEvent, _| heard.borrow_mut().push(event.clone())).detach());
    cx.run_until_parked();
    (Drawn { list, asked, marked }, cx)
}

impl Drawn {
    fn focus(&self, cx: &mut VisualTestContext) {
        cx.update(|window, cx| self.list.focus_handle(cx).focus(window, cx));
        cx.run_until_parked();
    }

    /// The rows that were drawn with the keyboard on them.
    fn under_cursor(&self, cx: &mut VisualTestContext) -> Vec<SharedString> {
        self.marked.borrow_mut().clear();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        self.marked.borrow().iter().filter(|(_, cursor)| **cursor).map(|(key, _)| key.clone()).collect()
    }
}

#[gpui::test]
fn a_row_is_told_of_the_cursor_only_while_the_list_has_the_keyboard(cx: &mut TestAppContext) {
    let (drawn, cx) = drawn(cx);
    drawn.focus(cx);
    cx.simulate_keystrokes("down down");
    assert_eq!(drawn.under_cursor(cx), ["b"]);
    cx.update(|window, cx| window.blur(cx));
    cx.run_until_parked();
    assert!(drawn.under_cursor(cx).is_empty());
}

#[gpui::test]
fn the_menu_keys_ask_for_the_menu_of_the_row_under_the_cursor(cx: &mut TestAppContext) {
    let (drawn, cx) = drawn(cx);
    drawn.focus(cx);
    cx.simulate_keystrokes("down down");
    for key in ["shift-f10", "menu"] {
        drawn.asked.borrow_mut().clear();
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        let asked = drawn.asked.borrow();
        assert!(matches!(asked.as_slice(), [ListEvent::Menu { key, .. }] if key == "b"), "{key}: {asked:?}");
    }
}
