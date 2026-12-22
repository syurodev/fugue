//! The sidebar's session tree (FUG-406): workspace groups, branch rows, team leads with their members, the
//! closed sessions' fold with "Show more", and the keyboard on top. It draws the rows the store flattened and hands
//! every gesture back to the store; it keeps only the focus and the virtualized list state.
//!
//! Keyboard (while the list has focus): up and down move, left folds or goes to the parent, right unfolds or goes
//! in, Home and End jump, Enter opens the session or folds the section.
//!
//! TODO(FUG-406): the workspace menu, rename and the memory badge of `Sidebar.tsx` are not here yet.

use std::ops::Range;

use fugue_store::{Nav, Row, SessionStore, WindowState};
use gpui::prelude::*;
use gpui::{div, list, App, ClickEvent, Context, Entity, FocusHandle, KeyDownEvent, ListAlignment, ListState, MouseDownEvent, Window};
use gpui_component::v_flex;

use crate::tree_row::{row_element, RowLook};
use gpui_component::Theme;
use ui_kit::px;

/// Extra pixels rendered above and below the viewport so fast scrolling does not pop in rows.
const LIST_OVERDRAW: f32 = 100.0;

/// Vertical gap between consecutive tree rows.
const ROW_GAP: f32 = 2.0;

#[derive(Debug, PartialEq, Eq)]
enum ListSync {
    Unchanged,
    Splice { old_range: Range<usize>, new_len: usize },
    Reset { len: usize },
}

fn row_keys_match(cached: &[String], rows: &[Row]) -> bool {
    cached.len() == rows.len() && cached.iter().zip(rows.iter()).all(|(k, r)| k == &r.key)
}

fn diff_row_keys(old: &[String], new: &[String]) -> ListSync {
    if old == new {
        return ListSync::Unchanged;
    }
    let prefix = old.iter().zip(new.iter()).take_while(|(a, b)| a == b).count();
    let old_rem = old.len() - prefix;
    let new_rem = new.len() - prefix;
    let suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take(old_rem.min(new_rem)).take_while(|(a, b)| a == b).count();
    let old_end = old.len() - suffix;
    let new_end = new.len() - suffix;
    if prefix == 0 && old_end == old.len() && new_end == new.len() {
        ListSync::Reset { len: new.len() }
    } else {
        ListSync::Splice { old_range: prefix..old_end, new_len: new_end - prefix }
    }
}

pub struct SessionTreeView {
    store: Entity<SessionStore>,
    /// The window this tree is in: the row it lights, its draft, and where an opened session goes.
    window: Entity<WindowState>,
    focus: FocusHandle,
    list: ListState,
    row_keys: Vec<String>,
}

impl SessionTreeView {
    pub fn new(store: Entity<SessionStore>, window: Entity<WindowState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |this, _, cx| {
            this.sync_list(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&window, |_, _, cx| cx.notify()).detach();
        // Row heights are measured once; a new text size measures them again.
        let mut text_size = cx.try_global::<Theme>().map(|theme| theme.font_size);
        cx.observe_global::<Theme>(move |this, cx| {
            let now = cx.try_global::<Theme>().map(|theme| theme.font_size);
            if std::mem::replace(&mut text_size, now) != now {
                this.list.remeasure();
                cx.notify();
            }
        })
        .detach();
        let mut view = Self {
            store,
            window,
            focus: cx.focus_handle(),
            list: ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW)),
            row_keys: Vec::new(),
        };
        view.sync_list(cx);
        view
    }

    /// Synchronizes `self.list` with `store.tree().rows()` without resetting scroll offset on status/activity ticks.
    fn sync_list(&mut self, cx: &Context<Self>) {
        let keys = {
            let state = self.store.read(cx);
            let rows = state.tree().rows();
            if row_keys_match(&self.row_keys, &rows) {
                return;
            }
            rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>()
        };
        match diff_row_keys(&self.row_keys, &keys) {
            ListSync::Unchanged => return,
            ListSync::Splice { old_range, new_len } => self.list.splice(old_range, new_len),
            ListSync::Reset { len } => self.list.reset(len),
        }
        self.row_keys = keys;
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
            let opened = self.store.update(cx, |store, cx| store.tree_activate_cursor(cx));
            if let Some(id) = opened {
                self.window.update(cx, |window, cx| window.row_opened(id, false, cx));
            }
            cx.stop_propagation();
        } else if let Some(nav) = Self::nav_of(&keystroke.key) {
            self.store.update(cx, |store, cx| store.tree_navigate(nav, cx));
            self.reveal_cursor(cx);
            cx.stop_propagation();
        }
    }

    /// The tree's focus handle: the keyboard cursor is drawn while it holds the focus.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Scrolls so the row under the cursor is on screen.
    pub fn reveal_cursor(&mut self, cx: &Context<Self>) {
        self.sync_list(cx);
        let tree = self.store.read(cx).tree();
        let at = tree.cursor().and_then(|key| tree.rows().iter().position(|r| r.key == key));
        if let Some(at) = at {
            self.list.scroll_to_reveal_item(at);
        }
    }
}

impl Render for SessionTreeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_list(cx);
        let focused = self.focus.is_focused(window);
        let (selected, cursor_key) = {
            let state = self.store.read(cx);
            let window = self.window.read(cx);
            let tree = state.tree();
            let rows = tree.rows();
            // A new-session draft is what the pane shows: no session row is lit while it is open. The row lit is this
            // window's own, not the one another window's active slot shows.
            let selected = if window.draft().is_some() { None } else { window.highlighted().map(str::to_owned) };
            let cursor_key = tree
                .cursor()
                .map(str::to_owned)
                .or_else(|| selected.as_ref().and_then(|s| rows.iter().find(|r| r.session_id() == Some(s)).map(|r| r.key.clone())));
            (selected, cursor_key)
        };

        let store_weak = self.store.downgrade();
        let window_weak = self.window.downgrade();
        let focus = self.focus.clone();
        let list_el = list(self.list.clone(), move |ix, _, cx| {
            store_weak
                .read_with(cx, |state, cx| {
                    let rows = state.tree().rows();
                    let row = rows.get(ix)?;
                    let look = RowLook {
                        selected: selected.as_deref().is_some_and(|s| row.session_id() == Some(s)),
                        cursor: focused && cursor_key.as_deref() == Some(row.key.as_str()),
                    };
                    let key = row.key.clone();
                    let row_store = store_weak.clone();
                    let row_window = window_weak.clone();
                    let row_focus = focus.clone();
                    let on_row = Box::new(move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                        window.focus(&row_focus, cx);
                        // Cmd (macOS) or Ctrl (elsewhere) opens the session beside the active slot.
                        let beside = event.modifiers().secondary(cx);
                        let key = key.clone();
                        let opened = row_store.update(cx, |store, cx| store.tree_activate(&key, cx)).ok().flatten();
                        if let Some(id) = opened {
                            row_window.update(cx, |window, cx| window.row_opened(id, beside, cx)).ok();
                        }
                    });
                    let chevron_key = row.key.clone();
                    let chevron_store = store_weak.clone();
                    let chevron_focus = focus.clone();
                    let on_chevron = Box::new(move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| {
                        window.focus(&chevron_focus, cx);
                        let chevron_key = chevron_key.clone();
                        chevron_store.update(cx, |store, cx| store.tree_toggle(&chevron_key, cx)).ok();
                    });
                    let el = row_element(row, look, on_row, on_chevron, cx);
                    if ix + 1 == rows.len() {
                        Some(el)
                    } else {
                        Some(div().w_full().pb(px(ROW_GAP)).child(el).into_any_element())
                    }
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| div().into_any_element())
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .px_3()
        .py_2();

        v_flex()
            .id("sidebar-tree")
            .key_context("SessionTree")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.on_key(event, cx)))
            .flex_1()
            .min_h_0()
            .child(list_el)
    }
}

#[cfg(test)]
mod tests {
    use super::{diff_row_keys, ListSync};

    fn keys(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn diff_row_keys_detects_unchanged_splice_and_reset() {
        assert_eq!(diff_row_keys(&keys(&[]), &keys(&[])), ListSync::Unchanged);
        assert_eq!(diff_row_keys(&keys(&["a", "b", "c"]), &keys(&["a", "b", "c"])), ListSync::Unchanged);

        // Insert in the middle (e.g. unfolding a group).
        assert_eq!(diff_row_keys(&keys(&["a", "d"]), &keys(&["a", "b", "c", "d"])), ListSync::Splice { old_range: 1..1, new_len: 2 });
        // Remove in the middle (e.g. folding a group).
        assert_eq!(diff_row_keys(&keys(&["a", "b", "c", "d"]), &keys(&["a", "d"])), ListSync::Splice { old_range: 1..3, new_len: 0 });
        // Replace one item at the tail (e.g. show more expanded).
        assert_eq!(diff_row_keys(&keys(&["a", "more"]), &keys(&["a", "b", "c"])), ListSync::Splice { old_range: 1..2, new_len: 2 });
        // Initial load / complete replacement / clear.
        assert_eq!(diff_row_keys(&keys(&[]), &keys(&["a", "b"])), ListSync::Reset { len: 2 });
        assert_eq!(diff_row_keys(&keys(&["a", "b"]), &keys(&["x", "y"])), ListSync::Reset { len: 2 });
        assert_eq!(diff_row_keys(&keys(&["a", "b"]), &keys(&[])), ListSync::Reset { len: 0 });
    }
}
