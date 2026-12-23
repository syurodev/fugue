//! The composer's caret menus (FUG-579): `/` for the host's commands and `@` for the workspace's files. The rules are in
//! `fugue-store` (`command_menu.rs`); this follows the input's text and caret, sends the reads, takes the keys before the
//! field does and makes a pick's edit. A pick only fills the prompt: it never sends.
//!
//! Keys are taken in the capture phase of the Kit input's own actions, so the field keeps the focus and every key the menu
//! leaves reaches it unchanged. While the input method composes nothing here runs: no key is taken and the menu stays as
//! it was.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{canvas, point, Bounds, Context, Focusable as _, Pixels, ScrollHandle, Window};
use gpui_component::input::{Enter, IndentInline, MoveDown, MoveEnd, MoveHome, MoveUp};

use fugue_store::{ComposerStore, MenuDecision, MenuKey, MenuState};
use ui_kit::{px, Morph};

use crate::composer::Composer;

/// How long the menu takes to open and to close: it appears while typing, so it is quick.
const DURATION_MS: (u64, u64) = (160, 120);

pub(crate) struct CaretMenu {
    pub(crate) state: MenuState,
    pub(crate) morph: Morph,
    /// The bounds of the menu's `/` or `@` as last painted, in the window.
    pub(crate) anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(crate) scroll: ScrollHandle,
}

impl Default for CaretMenu {
    fn default() -> Self {
        Self {
            state: MenuState::default(),
            morph: Morph::lasting(DURATION_MS.0, DURATION_MS.1),
            anchor: Rc::default(),
            scroll: ScrollHandle::new(),
        }
    }
}

impl Composer {
    pub(crate) fn field_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.input.focus_handle(cx).is_focused(window)
    }

    /// The menu is out and takes the pointer. A field without the keyboard has none.
    pub(crate) fn menu_visible(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.menu.state.is_open() && self.field_focused(window, cx)
    }

    /// Takes the input's text and caret to the menu and sends what it needs to read.
    pub(crate) fn sync_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.input.read(cx);
        // Uncommitted text opens, filters and closes nothing.
        if input.is_composing() || !self.field_focused(window, cx) {
            return;
        }
        let text = input.value().to_string();
        let caret = input.selected_range().is_empty().then(|| input.cursor());
        let context = self.store.read(cx).menu_context();
        let before = (self.menu.state.word().cloned(), self.menu.state.is_open());
        let reads = self.menu.state.update(&text, caret, context, &mut ComposerStore::menu_ticket);
        let changed = before != (self.menu.state.word().cloned(), self.menu.state.is_open());
        if !reads.is_empty() {
            self.store.update(cx, |store, cx| reads.into_iter().for_each(|(ticket, read)| store.read_menu(ticket, read, cx)));
        }
        if changed {
            cx.notify();
        }
    }

    /// A read answered.
    pub(crate) fn menu_answered(&mut self, ticket: u64, answer: Result<fugue_store::MenuAnswer, ()>, cx: &mut Context<Self>) {
        if self.menu.state.answer(ticket, answer) {
            self.scroll_to_cursor();
            cx.notify();
        }
    }

    /// The host's command list may have moved: an open slash menu reads it again.
    pub(crate) fn menu_stale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menu_visible(window, cx) {
            return;
        }
        if let Some((ticket, read)) = self.menu.state.refresh(&mut ComposerStore::menu_ticket) {
            self.store.update(cx, |store, cx| store.read_menu(ticket, read, cx));
        }
    }

    fn scroll_to_cursor(&mut self) {
        let Some(view) = self.menu.state.view() else { return };
        let cursor = self.menu.state.cursor().unwrap_or(0);
        // The place of the cursor's row among the list's children: the header, the headings and the rows.
        let mut child = usize::from(!view.header.is_empty());
        let mut row = 0;
        for section in &view.sections {
            child += usize::from(!section.label.is_empty());
            if cursor < row + section.items.len() {
                child += cursor - row;
                break;
            }
            row += section.items.len();
            child += section.items.len();
        }
        // The first row brings the header and its heading back with it.
        if view.items().take(cursor).all(|item| item.disabled) {
            self.menu.scroll.set_offset(point(px(0.0), px(0.0)));
        } else {
            self.menu.scroll.scroll_to_item(child);
        }
    }

    /// True when the menu took the key.
    pub(crate) fn menu_key(&mut self, key: MenuKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.input.read(cx).is_composing() || !self.field_focused(window, cx) {
            return false;
        }
        // A key may arrive before the last edit was seen.
        self.sync_menu(window, cx);
        match self.menu.state.decide(key) {
            MenuDecision::Pass => return false,
            MenuDecision::Swallow => {}
            MenuDecision::Move => {
                self.menu.state.move_cursor(key);
                self.scroll_to_cursor();
            }
            MenuDecision::Pick => {
                if let Some(at) = self.menu.state.cursor() {
                    self.pick_command(at, window, cx);
                }
            }
            MenuDecision::Dismiss => self.menu.state.dismiss(),
        }
        cx.notify();
        true
    }

    /// Fills the prompt with row `at`. Nothing is sent.
    pub(crate) fn pick_command(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.menu.state.pick(at) else { return };
        self.input.update(cx, |input, cx| {
            input.set_selected_range(edit.range, cx);
            input.replace(edit.insert, window, cx);
            input.set_selected_range(edit.caret..edit.caret, cx);
        });
        self.report_typed(cx);
        self.sync_menu(window, cx);
        cx.notify();
    }

    /// `el` (the composer's box) with the menu's keys taken before the field.
    pub(crate) fn menu_keys<E: InteractiveElement>(&self, el: E, cx: &mut Context<Self>) -> E {
        macro_rules! take {
            ($el:expr, $action:ty, $key:expr) => {
                $el.capture_action(cx.listener(|this, _: &$action, window, cx| {
                    if this.menu_key($key, window, cx) {
                        cx.stop_propagation();
                    }
                }))
            };
        }
        // Shift+Enter breaks the line and Ctrl+Enter is the field's own.
        let el = el.capture_action(cx.listener(|this, enter: &Enter, window, cx| {
            if !enter.shift && !enter.secondary && this.menu_key(MenuKey::Enter, window, cx) {
                cx.stop_propagation();
            }
        }));
        let el = take!(el, MoveUp, MenuKey::Up);
        let el = take!(el, MoveDown, MenuKey::Down);
        let el = take!(el, MoveHome, MenuKey::Home);
        let el = take!(el, MoveEnd, MenuKey::End);
        // Escape is `composer_input.rs`'s: it asks the menu first.
        take!(el, IndentInline, MenuKey::Tab)
    }

    /// Notes where the menu's sign was painted. It stands after the field in the box, so the field has painted first.
    pub(crate) fn menu_anchor(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (anchor, input, id) = (self.menu.anchor.clone(), self.input.clone(), cx.entity_id());
        let start = self.menu.state.word().map(|w| w.start);
        canvas(
            |_, _, _| {},
            move |_, _, window, cx| {
                let Some(start) = start else { return };
                let Some(bounds) = input.read(cx).range_to_bounds(&(start..start)) else { return };
                if anchor.replace(Some(bounds)) != Some(bounds) {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
        )
        .absolute()
        .size_0()
    }
}
