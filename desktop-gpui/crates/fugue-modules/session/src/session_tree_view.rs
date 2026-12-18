//! The sidebar's session tree (FUG-406): workspace groups, branch rows, team leads with their members, the
//! closed sessions' fold with "Show more", and the keyboard on top. It draws the rows the store flattened and hands
//! every gesture back to the store; it keeps only the focus and the scroll position.
//!
//! Keyboard (while the list has focus): up and down move, left folds or goes to the parent, right unfolds or goes
//! in, Home and End jump, Enter opens the session or folds the section.
//!
//! TODO(FUG-408): the rows are all built and drawn on every render; a long tree needs a virtualized list
//! (gpui `list` with variable row heights) so only the visible rows are laid out.
//! TODO(FUG-406): the workspace menu, rename and the memory badge of `Sidebar.tsx` are not here yet.

use fugue_store::{Nav, SessionStore};
use gpui::prelude::*;
use gpui::{div, px, Context, Entity, FocusHandle, KeyDownEvent, ScrollHandle, Window};
use gpui_component::v_flex;

use crate::tree_row::{row_element, RowLook};

pub struct SessionTreeView {
    store: Entity<SessionStore>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl SessionTreeView {
    pub fn new(store: Entity<SessionStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self { store, focus: cx.focus_handle(), scroll: ScrollHandle::new() }
    }

    fn nav_of(key: &str) -> Option<Nav> {
        Some(match key {
            "up" => Nav::Up,
            "down" => Nav::Down,
            "left" => Nav::Left,
            "right" => Nav::Right,
            "home" => Nav::Home,
            "end" => Nav::End,
            _ => return None,
        })
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() {
            return;
        }
        if keystroke.key == "enter" {
            self.store.update(cx, |store, cx| store.tree_activate_cursor(cx));
            cx.stop_propagation();
        } else if let Some(nav) = Self::nav_of(&keystroke.key) {
            self.store.update(cx, |store, cx| store.tree_navigate(nav, cx));
            self.reveal_cursor(cx);
            cx.stop_propagation();
        }
    }

    /// Scrolls so the row under the cursor is on screen.
    fn reveal_cursor(&self, cx: &Context<Self>) {
        let tree = self.store.read(cx).tree();
        let at = tree.cursor().and_then(|key| tree.rows().iter().position(|r| r.key == key));
        if let Some(at) = at {
            self.scroll.scroll_to_item(at);
        }
    }
}

impl Render for SessionTreeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        let state = self.store.read(cx);
        let tree = state.tree();
        let rows = tree.rows();
        // A new-session draft is what the pane shows: no session row is lit while it is open.
        let selected = if state.draft().is_some() { None } else { tree.selected().map(str::to_owned) };
        let cursor = tree.cursor().map(str::to_owned);
        let cursor_key =
            cursor.or_else(|| selected.as_ref().and_then(|s| rows.iter().find(|r| r.session_id() == Some(s)).map(|r| r.key.clone())));

        let elements: Vec<_> = rows
            .iter()
            .map(|row| {
                let look = RowLook {
                    selected: selected.as_deref().is_some_and(|s| row.session_id() == Some(s)),
                    cursor: focused && cursor_key.as_deref() == Some(row.key.as_str()),
                };
                let key = row.key.clone();
                let on_row = cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.store.update(cx, |store, cx| store.tree_activate(&key, cx));
                });
                let chevron_key = row.key.clone();
                let on_chevron = cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus, cx);
                    this.store.update(cx, |store, cx| store.tree_toggle(&chevron_key, cx));
                });
                row_element(row, look, Box::new(on_row), Box::new(on_chevron), cx)
            })
            .collect();

        v_flex()
            .id("sidebar-tree")
            .key_context("SessionTree")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.on_key(event, cx)))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_3()
            .py_2()
            .gap(px(2.0))
            .children(elements)
            .child(div().h(px(1.0)))
    }
}
