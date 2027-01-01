//! The virtual list (FUG-449): rows of any height, a keyboard cursor, a selection, folding groups and trees, sticky
//! group headers. The rules are in `list_model.rs`; this draws them on gpui's `list`, which builds only the rows it
//! draws and keeps their measured heights.
//!
//! The caller hands over the flat rows ([`VirtualList::set_rows`]) and the selection, draws what is inside a row,
//! and answers the [`ListEvent`]s. The list draws indent, chevron, hover, selection and the cursor ring.
//!
//! Keys, only while the list itself has the focus (so a field inside a row or near the list keeps its own): up/down
//! or K/J, PageUp/PageDown, Home/End, left (fold, or go to the parent), right (unfold, or go in), Enter or Space, and
//! the menu key or Shift+F10, which asks for the row's menu as a right click does.
//!
//! A row is a hover group named by its key, so what is drawn in it can show on hover.
//!
//! Owner: the Kit layer (FUG-449). Callers: the Database tree (FUG-529).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    div, list, point, AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, Hsla, KeyDownEvent, ListAlignment, ListOffset,
    ListState, Modifiers, Pixels, Point, SharedString, Window,
};
use gpui_component::scroll::Scrollbar;
use gpui_component::Theme;

use crate::context_menu::is_menu_key;
use crate::list_model::{ListEvent, ListKey, ListModel, ListRow, Rows};
use crate::px;
use crate::state_change::{next_press, Press};
use crate::theme::{Tokens, ROW_H, TEXT_BODY};
use crate::virtual_list_row::{row_element, Frame, ROW_GAP};
use crate::virtual_list_sticky::after_list;

/// Extra pixels built above and below the viewport, so fast scrolling does not pop rows in and the next row's height
/// is known before the cursor reaches it.
const OVERDRAW: f32 = 100.0;

/// What a row's content is drawn from.
pub struct RowState<'a> {
    pub row: &'a ListRow,
    pub selected: bool,
    /// The copy of a group header that stays at the top.
    pub sticky: bool,
    /// The keyboard is in the list, or in a control of this row, and the cursor is here: a control that shows on
    /// hover shows now too.
    pub cursor: bool,
}

/// Draws the content of one row. Called only for rows that are drawn (and again each frame), so it should look its
/// data up by key and not walk it. It must not update the list.
pub type RenderRow = Rc<dyn Fn(&RowState, &mut Window, &mut App) -> AnyElement>;

pub struct VirtualList {
    model: ListModel,
    list: ListState,
    focus: FocusHandle,
    render: RenderRow,
    sticky: bool,
    surface: fn(&Tokens) -> Hsla,
    /// The row to bring into view while the list is laid out.
    reveal: Rc<RefCell<Option<SharedString>>>,
    /// When each row was last folded or unfolded, for its chevron.
    presses: Rc<RefCell<HashMap<SharedString, Press>>>,
    header_height: Rc<Cell<Pixels>>,
    /// The width the guessed heights were last given at.
    guessed_at: Rc<Cell<Pixels>>,
}

impl EventEmitter<ListEvent> for VirtualList {}

impl Focusable for VirtualList {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl VirtualList {
    pub fn new(
        render: impl Fn(&RowState, &mut Window, &mut App) -> AnyElement + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        cx.on_focus(&focus, window, |this, window, cx| {
            // Reached with Tab: show where the arrows start from. A click puts the cursor itself.
            if window.last_input_was_keyboard() {
                this.model.ensure_cursor();
            }
            cx.notify();
        })
        .detach();
        cx.on_blur(&focus, window, |_, _, cx| cx.notify()).detach();
        let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        // Row heights are measured once; a new text size measures them again.
        let mut text_size = cx.try_global::<Theme>().map(|theme| theme.font_size);
        cx.observe_global::<Theme>(move |this: &mut Self, cx| {
            let now = cx.try_global::<Theme>().map(|theme| theme.font_size);
            if std::mem::replace(&mut text_size, now) != now {
                this.list.remeasure();
                cx.notify();
            }
        })
        .detach();
        Self {
            model: ListModel::default(),
            list,
            focus,
            render: Rc::new(render),
            sticky: false,
            surface: |t| t.canvas_bg,
            reveal: Rc::default(),
            presses: Rc::default(),
            header_height: Rc::default(),
            guessed_at: Rc::default(),
        }
    }

    /// Keeps the current group's header at the top.
    pub fn sticky_headers(mut self) -> Self {
        self.sticky = true;
        self
    }

    /// The colour the list stands on, which a sticky header paints itself with. The default is the canvas.
    pub fn surface(mut self, surface: fn(&Tokens) -> Hsla) -> Self {
        self.surface = surface;
        self
    }

    /// Takes the rows as they are now. The row at the top of the view stays there while rows come and go above it,
    /// and a list at its top stays at its top. Cheap when nothing changed but still walks the rows once: call it
    /// when the data changes, not each frame.
    pub fn set_rows(&mut self, rows: Vec<ListRow>, cx: &mut Context<Self>) {
        let (top, old) = (self.list.logical_scroll_top(), self.model.rows());
        if let Some(splice) = self.model.set_rows(rows) {
            self.list.splice(splice.old, splice.new_len);
            guess_heights(&self.list);
            keep_top(&self.list, top, &old, &self.model.rows());
        }
        cx.notify();
    }

    /// The row the caller shows as chosen; the cursor goes there. It does not scroll: see [`Self::reveal`].
    pub fn set_selected(&mut self, key: Option<SharedString>, cx: &mut Context<Self>) {
        self.model.set_selected(key);
        cx.notify();
    }

    pub fn cursor(&self) -> Option<&SharedString> {
        self.model.cursor()
    }

    /// The row drawn as selected.
    pub fn selected(&self) -> Option<&SharedString> {
        self.model.selected()
    }

    /// Scrolls until the row of `key` is in view, clear of a sticky header.
    pub fn reveal(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(ix) = self.model.rows().position(key) else { return };
        // A place worked out from heights that are known, or one that is in view already, is taken. Any other row is
        // put at the top first; the layout then has the heights it needs to move it clear of a header.
        let top = self.list.logical_scroll_top();
        let known = self.list.bounds_for_item(ix).is_some();
        if ix > top.item_ix {
            self.list.scroll_to_reveal_item(ix);
        }
        let moved = self.list.logical_scroll_top() != top;
        if ix <= top.item_ix || (moved && !known) {
            self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.0) });
        }
        *self.reveal.borrow_mut() = Some(SharedString::from(key.to_owned()));
        cx.notify();
    }

    /// How many rows a page key moves over: those fully in view, less one that stays.
    fn page(&self) -> usize {
        let bottom = self.list.viewport_bounds().bottom();
        let top = self.list.logical_scroll_top().item_ix;
        let shown = (top..self.list.item_count()).take_while(|&ix| self.list.bounds_for_item(ix).is_some_and(|b| b.bottom() <= bottom));
        shown.count().saturating_sub(1)
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // A field inside a row passes its keys up through here; they are not the list's.
        if !self.focus.is_focused(window) {
            return;
        }
        if is_menu_key(event) {
            cx.stop_propagation();
            return self.menu_at_cursor(cx);
        }
        let keystroke = &event.keystroke;
        let Some(key) = ListKey::from_keystroke(&keystroke.key, keystroke.modifiers) else { return };
        cx.stop_propagation();
        let page = self.page();
        let events = self.model.press(key, page, keystroke.modifiers);
        if let Some(cursor) = self.model.cursor().cloned() {
            self.reveal(&cursor, cx);
        }
        self.emit(events, cx);
    }

    fn menu_at_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.model.cursor().cloned() else { return };
        let Some(ix) = self.model.rows().position(&key) else { return };
        // A row that was scrolled away is brought back, and its menu opens at the top of the list.
        let view = self.list.viewport_bounds();
        let at = match self.list.bounds_for_item(ix).filter(|row| row.bottom() > view.top() && row.top() < view.bottom()) {
            Some(row) => point(row.left() + px(ROW_H), row.bottom()),
            None => point(view.left() + px(ROW_H), view.top() + px(ROW_H)),
        };
        self.reveal(&key, cx);
        self.emit(vec![ListEvent::Menu { key, at }], cx);
    }

    /// A right click on the row of `key`.
    pub(crate) fn menu_of(&mut self, key: &SharedString, at: Point<Pixels>, cx: &mut Context<Self>) {
        let mut events = self.model.point_at(key);
        if self.model.cursor() == Some(key) {
            events.push(ListEvent::Menu { key: key.clone(), at });
        }
        self.emit(events, cx);
    }

    /// The caller folded or unfolded `key` on an `Activate`: its chevron turns as on a press of its own.
    pub fn pressed(&mut self, key: &SharedString) {
        let mut presses = self.presses.borrow_mut();
        let press = next_press(presses.get(key).copied(), Instant::now());
        presses.insert(key.clone(), press);
    }

    pub(crate) fn click(&mut self, key: &str, modifiers: Modifiers, cx: &mut Context<Self>) {
        let events = self.model.click(key, modifiers);
        self.emit(events, cx);
    }

    pub(crate) fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        let events = self.model.toggle(key).into_iter().collect();
        self.emit(events, cx);
    }

    /// A press on the header that stays at the top: folding it brings the real header into view first, so it does not
    /// leave with its rows.
    pub(crate) fn click_sticky(&mut self, key: &str, modifiers: Modifiers, cx: &mut Context<Self>) {
        if let Some(ix) = self.model.rows().position(key) {
            self.list.scroll_to(ListOffset { item_ix: ix, offset_in_item: px(0.0) });
        }
        self.click(key, modifiers, cx);
    }

    fn emit(&mut self, events: Vec<ListEvent>, cx: &mut Context<Self>) {
        for event in events {
            if let ListEvent::Toggle { key, .. } = &event {
                self.pressed(key);
            }
            cx.emit(event);
        }
        cx.notify();
    }
}

/// Counts a row that was never drawn as one line high, so the scrollbar is about right from the start; drawn rows keep
/// the height they had. The list measures the rows in view again in its next layout.
pub(crate) fn guess_heights(list: &ListState) {
    // It changes the state that every clone shares.
    let _ = list.clone().with_uniform_item_height(px(ROW_H + ROW_GAP));
}

/// Puts the row that was at the top, or the first one after it that remains, back where it was.
fn keep_top(list: &ListState, top: ListOffset, old: &Rows, new: &Rows) {
    if top.item_ix == 0 && top.offset_in_item == px(0.0) {
        list.scroll_to(top);
        return;
    }
    let found = (top.item_ix..old.len()).find_map(|was| Some((was, new.position(&old.get(was)?.key)?)));
    if let Some((was, item_ix)) = found {
        let offset_in_item = if was == top.item_ix { top.offset_in_item } else { px(0.0) };
        list.scroll_to(ListOffset { item_ix, offset_in_item });
    }
}

impl Render for VirtualList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let frame = Frame {
            rows: self.model.rows(),
            cursor: self.model.cursor().cloned(),
            selected: self.model.selected().cloned(),
            focused: self.focus.is_focused(window),
            holds_focus: self.focus.contains_focused(window, cx),
            render: self.render.clone(),
            list: cx.weak_entity(),
            focus: self.focus.clone(),
            reveal: self.reveal.clone(),
            presses: self.presses.clone(),
            sticky: self.sticky,
            header_height: self.header_height.clone(),
            guessed_at: self.guessed_at.clone(),
            surface: (self.surface)(t),
        };
        let fg = t.fg;
        let rows = frame.clone();
        div()
            .id("virtual-list")
            .key_context("VirtualList")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .text_size(px(TEXT_BODY))
            .text_color(fg)
            .child(list(self.list.clone(), move |ix, window, cx| row_element(&rows, ix, false, window, cx)).size_full())
            .child(after_list(frame, self.list.clone()))
            .child(div().absolute().inset_0().child(Scrollbar::vertical(&self.list)))
    }
}

#[cfg(test)]
#[path = "virtual_list_tests.rs"]
mod tests;
