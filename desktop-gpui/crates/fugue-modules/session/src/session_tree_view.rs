//! The sidebar's session tree (FUG-406): workspace groups, their sessions (open and closed together), team leads
//! with their members, "Show more" for the older ones, and the keyboard on top. It draws the rows the store
//! flattened and hands every gesture back to the store; it keeps only the focus, the virtualized list state and the
//! card of a lead row (FUG-591).
//!
//! Keyboard (while the list has focus): up and down move, left folds or goes to the parent, right unfolds or goes
//! in, Home and End jump, Enter opens the session, folds the row or shows more, the cursor going to the first new row.
//!
//! TODO(FUG-406): the workspace menu, rename and the memory badge of `Sidebar.tsx` are not here yet.

use std::collections::HashMap;
use std::time::Duration;

use fugue_store::{LinkState, Nav, Row, RowKind, SessionStore, TreeArrivals, WindowState, ENTER_MS, LOADING_NOTE};
use gpui::prelude::*;
use gpui::{
    div, list, size, App, Bounds, ClickEvent, Context, Entity, FocusHandle, HoverListenerMode, KeyDownEvent, ListAlignment, ListState,
    MouseDownEvent, Pixels, SharedString, Window,
};
use gpui_component::v_flex;

use crate::pull_card::PullCard;
use crate::team_card::TeamCard;
use crate::tree_new_session::{self, Buttons};
use crate::tree_row::{row_element, OnHover, RowLook};
use gpui_component::Theme;
use ui_kit::{after_layout, appear, button, delayed, px, waiting_rows, ButtonKind, ControlSize, Tokens, TEXT_SM};

/// Extra pixels rendered above and below the viewport so fast scrolling does not pop in rows.
const LIST_OVERDRAW: f32 = 100.0;

/// Vertical gap between consecutive tree rows.
const ROW_GAP: f32 = 2.0;

/// The lead's session, when the row is a team lead's.
fn lead_of(row: &Row) -> Option<&str> {
    match &row.kind {
        RowKind::Lead { session, .. } => Some(&session.session_id),
        _ => None,
    }
}

/// Where row `ix` of `count` is in the window, while any of it shows in the list. A row's item holds the gap under it.
fn row_bounds(list: &ListState, ix: usize, count: usize) -> Option<Bounds<Pixels>> {
    let item = list.bounds_for_item(ix)?;
    let view = list.viewport_bounds();
    let gap = if ix + 1 == count { px(0.0) } else { px(ROW_GAP) };
    let shows = item.bottom() - gap > view.top() && item.top() < view.bottom();
    shows.then(|| Bounds::new(item.origin, size(item.size.width, item.size.height - gap)))
}

#[path = "session_tree_sync.rs"]
mod sync;
use sync::{diff_row_keys, row_keys_match, ListSync};

#[path = "session_tree_cards.rs"]
mod cards;

pub struct SessionTreeView {
    pub(crate) store: Entity<SessionStore>,
    /// The window this tree is in: the row it lights, its draft, and where an opened session goes.
    window: Entity<WindowState>,
    focus: FocusHandle,
    list: ListState,
    row_keys: Vec<String>,
    /// The store's count of cursor moves already seen.
    moved: u64,
    /// The row under the cursor was scrolled to before it was measured, and is scrolled to once more.
    unmeasured: bool,
    /// Which rows arrived while the tree was on screen, and so fade in (FUG-574).
    arrivals: TreeArrivals,
    card: Entity<TeamCard>,
    /// The focus of each workspace row's New session, by the row's key.
    new_buttons: HashMap<String, FocusHandle>,
    /// The workspace row under the pointer, which shows its button (`tree_new_session.rs`).
    pub(crate) hovered: Option<String>,
    /// The card of a session's row, under the pointer or from Space (FUG-685).
    pulls: Entity<PullCard>,
}

impl SessionTreeView {
    pub fn new(store: Entity<SessionStore>, window: Entity<WindowState>, os_window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe_in(&store, os_window, |this, _, window, cx| {
            this.sync_list(cx);
            // The cursor moved to the rows "Show more" brought, with no key to scroll: every window hears of it, and only
            // the tree that has the keys follows. A tree keeps its focus in a window that is not active.
            let moved = this.store.read(cx).tree().moved();
            if std::mem::replace(&mut this.moved, moved) != moved && window.is_window_active() && this.focus.is_focused(window) {
                this.reveal_cursor(cx);
                this.unmeasured = true;
            }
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
        let focus = cx.focus_handle().tab_stop(true);
        Self::watch_hold(&store, &focus, os_window, cx);
        let card = cx.new(|cx| TeamCard::rows(store.clone(), window.clone(), focus.clone(), os_window, cx));
        let key = window.read(cx).key();
        let pulls = cx.new(|cx| PullCard::new(store.clone(), key, card.clone(), focus.clone(), os_window, cx));
        let moved = store.read(cx).tree().moved();
        let mut view = Self {
            store,
            window,
            focus,
            list: ListState::new(0, ListAlignment::Top, px(LIST_OVERDRAW)),
            row_keys: Vec::new(),
            moved,
            unmeasured: false,
            arrivals: TreeArrivals::default(),
            card,
            new_buttons: HashMap::new(),
            hovered: None,
            pulls,
        };
        view.sync_list(cx);
        view
    }

    /// Synchronizes `self.list` with `store.tree().rows()` without resetting scroll offset on status/activity ticks.
    fn sync_list(&mut self, cx: &Context<Self>) {
        self.arrivals.observe(self.store.read(cx).tree());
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

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        // A button inside a row has its own keys.
        if keystroke.modifiers.modified() || !self.focus.is_focused(window) {
            return;
        }
        self.hold(true, true, cx);
        if keystroke.key == "space" {
            self.open_pull_card(window, cx);
            cx.stop_propagation();
            return;
        }
        // Any other key of the tree takes a card the pointer opened down.
        self.pulls.update(cx, |card, cx| card.close(window, cx));
        if keystroke.key == "enter" {
            let opened = self.store.update(cx, |store, cx| store.tree_activate_cursor(cx));
            if let Some(id) = opened {
                if !self.open_team(&id, cx) {
                    self.window.update(cx, |window, cx| window.row_opened(id, false, cx));
                }
            }
            cx.stop_propagation();
        } else if let Some(nav) = Self::nav_of(&keystroke.key) {
            self.store.update(cx, |store, cx| store.tree_navigate(nav, cx));
            self.reveal_cursor(cx);
            cx.stop_propagation();
        }
    }

    /// What stands in for the rows while the host has not listed the workspaces: a placeholder while it is waited for,
    /// else why there is nothing. `None` once the list is known, or with no host to wait for.
    fn unlisted(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let store = self.store.read(cx);
        let tree = store.tree();
        if tree.listed() || !matches!(store.link(), LinkState::Connecting | LinkState::Connected { .. }) {
            return None;
        }
        if !tree.list_failed() {
            return Some(waiting_rows("tree-wait", "Loading sessions\u{2026}", cx).into_any_element());
        }
        let text = div().text_size(px(TEXT_SM)).text_color(Tokens::of(cx).fg_muted).child("Could not load the sessions.");
        let store = self.store.clone();
        let retry = button("tree-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.tree_retry(cx)));
        Some(v_flex().gap_2().items_start().px_3().py_3().child(text).child(retry).into_any_element())
    }

    /// Enter on a team lead's row opens its card, scrolled into view first. False for any other row.
    fn open_team(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let rows = self.store.read(cx).tree().rows();
        let cursor = self.store.read(cx).tree().cursor().map(str::to_owned);
        let Some(ix) = rows.iter().position(|row| Some(&row.key) == cursor.as_ref() && lead_of(row) == Some(id)) else { return false };
        self.reveal_cursor(cx);
        let at = row_bounds(&self.list, ix, rows.len());
        self.card.update(cx, |card, cx| card.press_row(id.to_owned(), at, cx));
        cx.notify();
        true
    }

    /// Takes the card down, for a sidebar that is being hidden.
    pub fn dismiss_card(&mut self, cx: &mut Context<Self>) {
        // Put away with the sidebar, the tree hears of no pointer leaving it.
        self.hold(false, false, cx);
        self.pulls.update(cx, |card, cx| card.dismiss(cx));
        self.card.update(cx, |card, cx| card.dismiss(cx));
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
        if ui_kit::motion_off(window, cx) {
            self.arrivals.hush();
        }
        for row in self.store.read(cx).tree().rows().iter().filter(|row| matches!(row.kind, RowKind::Workspace { .. })) {
            if !self.new_buttons.contains_key(&row.key) {
                self.new_buttons.insert(row.key.clone(), cx.focus_handle());
            }
        }
        let focused = self.focus.is_focused(window);
        if std::mem::take(&mut self.unmeasured) {
            // A row not yet measured has no height to the list, so the first reveal stops short of it. This draw measures.
            after_layout(window, cx, &self.focus, |this, cx| {
                this.reveal_cursor(cx);
                cx.notify();
            });
        }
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

        let unlisted = self.unlisted(cx);
        let store_weak = self.store.downgrade();
        let follow = self.follow_row(store_weak.clone());
        let card_weak = self.card.downgrade();
        let pulls_weak = self.pulls.downgrade();
        let list_state = self.list.clone();
        let window_weak = self.window.downgrade();
        let focus = self.focus.clone();
        let tree_view = cx.entity().downgrade();
        let buttons = Buttons { focus: self.new_buttons.clone(), hovered: self.hovered.clone(), window: window_weak.clone() };
        let list_el = list(self.list.clone(), move |ix, window, cx| {
            // How far a row that just arrived has faded, read before the store is borrowed.
            let still = ui_kit::motion_off(window, cx);
            let fade = tree_view.upgrade().and_then(|view| {
                let this = view.read(cx);
                let rows = this.store.read(cx).tree().rows();
                let row = rows.get(ix)?;
                this.arrivals.fade(row.identity()?, still)
            });
            let item = store_weak
                .read_with(cx, |state, cx| {
                    let rows = state.tree().rows();
                    let row = rows.get(ix)?;
                    let look = RowLook {
                        selected: selected.as_deref().is_some_and(|s| row.session_id() == Some(s)),
                        cursor: focused && cursor_key.as_deref() == Some(row.key.as_str()),
                        press: state.tree().pressed(&row.key),
                    };
                    let key = row.key.clone();
                    let row_store = store_weak.clone();
                    let row_window = window_weak.clone();
                    let row_focus = focus.clone();
                    let lead = lead_of(row).map(str::to_owned);
                    let session = row.session_id().map(str::to_owned);
                    let (pulls, hover_list, hover_count) = (pulls_weak.clone(), list_state.clone(), rows.len());
                    let pressed = pulls_weak.clone();
                    let (card, list_state, count) = (card_weak.clone(), list_state.clone(), rows.len());
                    let on_row = Box::new(move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                        window.focus(&row_focus, cx);
                        pressed.update(cx, |card, cx| card.close(window, cx)).ok();
                        // Cmd (macOS) or Ctrl (elsewhere) opens the session beside the active slot.
                        let beside = event.modifiers().secondary(cx);
                        let key = key.clone();
                        let opened = row_store.update(cx, |store, cx| store.tree_activate(&key, cx)).ok().flatten();
                        // A team lead's row grows its card and opens nothing; Cmd/Ctrl+click still opens beside.
                        if let Some(lead) = lead.as_ref().filter(|_| !beside) {
                            let at = row_bounds(&list_state, ix, count);
                            card.update(cx, |card, cx| card.press_row(lead.clone(), at, cx)).ok();
                        } else if let Some(id) = opened {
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
                    let action = tree_new_session::of_row(row, &buttons, look.cursor, window, cx);
                    let on_hover: OnHover = match (&session, &action) {
                        (None, Some(_)) => tree_new_session::hover(tree_view.clone(), row.key.clone()),
                        _ => Box::new(move |over, window, cx| {
                            let Some(session) = &session else { return };
                            let at = row_bounds(&hover_list, ix, hover_count);
                            pulls.update(cx, |card, cx| card.hover_row(session, *over, at, window, cx)).ok();
                        }),
                    };
                    let el = row_element(row, look, on_row, on_chevron, on_hover, action, cx);
                    let el = match &row.kind {
                        RowKind::Note(LOADING_NOTE) => delayed(SharedString::from(row.key.clone()), div().child(el)).into_any_element(),
                        _ => el,
                    };
                    Some((el, ix + 1 == rows.len()))
                })
                .ok()
                .flatten();
            let Some((el, last)) = item else { return div().into_any_element() };
            // The wrapper is always there, so a row is the same element during and after its fade.
            let wrapper = div().w_full().when(!last, |el| el.pb(px(ROW_GAP))).child(el);
            let wrapper = match fade {
                Some(fade) => {
                    let (age, delay, rise) = (fade.age_ms, fade.delay_ms, ENTER_MS);
                    let [age, delay, rise] = [age, delay, rise].map(Duration::from_millis);
                    appear(wrapper, age, delay, rise, window, cx)
                }
                None => wrapper,
            };
            wrapper.into_any_element()
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .px_3()
        .py_2();

        // The card stands outside the tree's key context, so that its keys are not the tree's.
        let tree = v_flex()
            .id("sidebar-tree")
            .on_hover(cx.listener(|this, over: &bool, _, cx| this.hold(false, *over, cx)))
            // A key pressed anywhere does not take a resting pointer off the list.
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .on_mouse_move(cx.listener(|this, _, _, cx| this.hold(false, true, cx)))
            .key_context("SessionTree")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| this.on_key(event, window, cx)))
            .flex_1()
            .min_h_0()
            .map(|el| match unlisted {
                Some(placeholder) => el.child(div().flex_1().min_h_0().child(placeholder)),
                None => el.child(list_el),
            })
            .child(follow);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(tree)
            .child(div().absolute().child(self.card.clone()))
            .child(div().absolute().child(self.pulls.clone()))
    }
}
