//! One row of the virtual list: what every list looks alike in. The caller draws the content.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    canvas, div, point, size, AnyElement, App, Bounds, ClickEvent, FocusHandle, Hsla, MouseButton, MouseDownEvent, Pixels, Role,
    SharedString, WeakEntity, Window,
};
use gpui_component::h_flex;

use crate::list_model::{ListRow, Rows};
use crate::px;
use crate::state_change::{Chevron, Press};
use crate::theme::{Tokens, RADIUS_ROW, ROW_H};
use crate::virtual_list::{RenderRow, RowState, VirtualList};

/// Vertical gap between rows, as in the session tree.
pub(crate) const ROW_GAP: f32 = 2.0;
/// How far each level steps in.
const INDENT: f32 = 14.0;
const CHEVRON: f32 = 12.0;
/// The tint of the selected row while the list has the focus.
const SELECTED_TINT: f32 = 0.18;

/// What the rows of one frame are drawn from.
#[derive(Clone)]
pub(crate) struct Frame {
    pub rows: Rc<Rows>,
    pub cursor: Option<SharedString>,
    pub selected: Option<SharedString>,
    pub focused: bool,
    /// The list or something in one of its rows has the keyboard.
    pub holds_focus: bool,
    pub render: RenderRow,
    pub list: WeakEntity<VirtualList>,
    pub focus: FocusHandle,
    pub reveal: Rc<RefCell<Option<SharedString>>>,
    pub presses: Rc<RefCell<HashMap<SharedString, Press>>>,
    pub sticky: bool,
    pub header_height: Rc<Cell<Pixels>>,
    pub guessed_at: Rc<Cell<Pixels>>,
    pub surface: Hsla,
}

/// Row `ix` with the gap under it, which is part of the row's height. `stuck` draws the header's copy at the top.
pub(crate) fn row_element(frame: &Frame, ix: usize, stuck: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let Some(row) = frame.rows.get(ix) else { return div().into_any_element() };
    let selected = frame.selected.as_ref() == Some(&row.key);
    let under_cursor = frame.holds_focus && frame.cursor.as_ref() == Some(&row.key);
    let content = (frame.render)(&RowState { row, selected, sticky: stuck, cursor: under_cursor }, window, cx);
    let el = chrome(frame, row, selected, stuck, content, cx);
    let last = ix + 1 == frame.rows.len() && !stuck;
    let reveal = (!stuck && frame.reveal.borrow().as_ref() == Some(&row.key)).then(|| reveal_probe(frame, ix, row.key.clone()));
    div().relative().w_full().when(!last, |el| el.pb(px(ROW_GAP))).child(el).children(reveal).into_any_element()
}

/// Asks the list, while it lays itself out, to bring this row into view. The list then measures the rows it needs.
fn reveal_probe(frame: &Frame, ix: usize, key: SharedString) -> impl IntoElement {
    let pending = frame.reveal.clone();
    // Room for the header that will stand over the top, unless this row is that header.
    let under_header = frame.sticky && frame.rows.group_of(ix).is_some_and(|g| g != ix);
    let above = if under_header { frame.header_height.get().max(px(ROW_H + ROW_GAP)) } else { px(0.0) };
    canvas(
        move |bounds, window, _| {
            if pending.borrow().as_ref() == Some(&key) {
                pending.borrow_mut().take();
                window.request_autoscroll(Bounds::new(
                    point(bounds.origin.x, bounds.origin.y - above),
                    size(bounds.size.width, bounds.size.height + above),
                ));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// A chevron that folds the row, or the same room left empty where other rows have one.
fn chevron(frame: &Frame, row: &ListRow, stuck: bool) -> Option<AnyElement> {
    let Some(open) = row.expanded else {
        let spaced = !row.group && frame.rows.has_expandable_items();
        return spaced.then(|| div().w(px(CHEVRON)).flex_shrink_0().into_any_element());
    };
    let (list, focus, key) = (frame.list.clone(), frame.focus.clone(), row.key.clone());
    let press = frame.presses.borrow().get(&row.key).copied();
    Some(
        div()
            .id("chevron")
            .role(Role::Button)
            .aria_label(if open { "Collapse" } else { "Expand" })
            .flex_shrink_0()
            .cursor_pointer()
            .child(Chevron::new(open, press, CHEVRON))
            // A header folds on a click anywhere. On an item a press folds and stops, so the row does not also act.
            .when(!row.group && !stuck, |el| {
                el.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    window.focus(&focus, cx);
                    list.update(cx, |list, cx| list.toggle(&key, cx)).ok();
                })
            })
            .into_any_element(),
    )
}

fn chrome(frame: &Frame, row: &ListRow, selected: bool, stuck: bool, content: AnyElement, cx: &App) -> AnyElement {
    let t = Tokens::of(cx);
    let ring = t.row_cursor();
    let under_cursor = frame.focused && frame.cursor.as_ref() == Some(&row.key);
    // Selected is an accent tint in the list that has the keyboard and a grey one elsewhere; hover is fainter still.
    let fill = selected.then(|| if frame.focused { t.status_info.opacity(SELECTED_TINT) } else { t.selected_wash });
    let hover = t.fill_soft;
    let (list, focus, key) = (frame.list.clone(), frame.focus.clone(), row.key.clone());
    let (selectable, pointed) = (row.selectable, row.selectable && !row.selects_only);
    let (spoken, open) = (row.spoken.clone(), row.expanded);
    let (menu_list, menu_focus, menu_key) = (list.clone(), focus.clone(), key.clone());
    h_flex()
        .id(row.key.clone())
        .when_some(spoken, |el, spoken| {
            let el = el.role(Role::TreeItem).aria_label(spoken).aria_selected(selected);
            el.when_some(open, |el, open| el.aria_expanded(open))
        })
        .group(row.key.clone())
        .w_full()
        .min_h(px(ROW_H))
        .pl(px(8.0 + INDENT * f32::from(row.depth)))
        .pr(px(8.0))
        .py_1()
        .gap_2()
        .items_center()
        .rounded(px(RADIUS_ROW))
        // Always there, so the ring does not move the row when it appears.
        .border_1()
        .border_color(if under_cursor { ring } else { ring.opacity(0.0) })
        .when_some(fill, |el, fill| el.bg(fill))
        .when(selectable, |el| {
            el.on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                window.focus(&menu_focus, cx);
                menu_list.update(cx, |list, cx| list.menu_of(&menu_key, event.position, cx)).ok();
            })
            .when(pointed, |el| el.cursor_pointer())
            .when(!selected, |el| el.hover(|style| style.bg(hover)))
            .on_click(move |event: &ClickEvent, window, cx| {
                let modifiers = event.modifiers();
                // A field inside the row keeps the focus it took.
                if !focus.contains_focused(window, cx) {
                    window.focus(&focus, cx);
                }
                list.update(cx, |list, cx| if stuck { list.click_sticky(&key, modifiers, cx) } else { list.click(&key, modifiers, cx) })
                    .ok();
            })
        })
        .children(chevron(frame, row, stuck))
        .child(div().flex_1().min_w_0().child(content))
        .into_any_element()
}
