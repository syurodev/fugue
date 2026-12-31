//! The context menu (FUG-450): opened at a point, over the window, in the look and with the motion of the composer's
//! menus (no border, the panel fill, a soft shadow, grown from where it was opened and shrunk back into it).
//!
//! The caller keeps one `ContextMenu` entity, draws it anywhere in the view and calls `open` with the rows: at the
//! pointer on a right click, or at the focused item for Shift+F10 and the Menu key (`is_menu_key`). Arrows, Home, End,
//! Enter and Escape drive it; a press outside closes it and goes no further; the keyboard goes back where it was.
//! Do not draw it inside a dialog's body.

use crate::dialog_rules::shown_file_name;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, point, size, AnyElement, App, Bounds, Context, FocusHandle, KeyDownEvent, Pixels, Point, ScrollHandle,
    SharedString, Window,
};
use gpui_component::h_flex;

use crate::menu_model::{menu_height, place, step, MenuEntry, MenuItem, Step, MARGIN, MENU_W, SEPARATOR_H};
use crate::morph::{morph_bounds, Morph};
use crate::reveal::{content_alpha, shape_at, surface_alpha};
use crate::theme::{Tokens, RADIUS_CONTROL, RADIUS_PANEL, TEXT_SM};
use crate::timing::Opening;
use crate::widgets::{lucide, ICON_MD};
use crate::{overlays, panel_row, panel_shadow, px, screen_px, PANEL_GAP, PANEL_INSET, PANEL_PAD};

/// Over the composer's panels and a dialog's layer.
const PRIORITY: usize = 30;

/// Whether this key press asks for the focused item's menu.
pub fn is_menu_key(event: &KeyDownEvent) -> bool {
    let stroke = &event.keystroke;
    stroke.key == "menu" || (stroke.key == "f10" && stroke.modifiers.shift)
}

type Pick = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

struct Shown {
    at: Point<Pixels>,
    entries: Rc<Vec<MenuEntry>>,
    on_pick: Pick,
    cursor: Option<usize>,
    /// Rows taken out of use since the menu opened, each with why.
    barred: Vec<(SharedString, SharedString)>,
    back: Option<FocusHandle>,
    epoch: u64,
}

pub struct ContextMenu {
    shown: Option<Shown>,
    open: bool,
    morph: Morph,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// Counts the openings.
    opening: u64,
}

impl Shown {
    fn why_barred(&self, id: &SharedString) -> Option<SharedString> {
        self.barred.iter().find(|(barred, _)| barred == id).map(|(_, why)| why.clone())
    }

    fn pickable(&self) -> Vec<bool> {
        let free = |entry: &MenuEntry| !matches!(entry, MenuEntry::Item(item) if self.why_barred(&item.id).is_some());
        self.entries.iter().map(|entry| entry.pickable() && free(entry)).collect()
    }
}

impl ContextMenu {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (morph, focus) = (Morph::lasting(Opening::SURFACE), cx.focus_handle());
        Self { shown: None, open: false, morph, focus, scroll: ScrollHandle::new(), opening: 0 }
    }

    /// The rows of the open menu that were taken out of use, each with why.
    pub fn barred(&self) -> &[(SharedString, SharedString)] {
        self.shown.as_ref().filter(|_| self.open).map_or(&[], |shown| &shown.barred)
    }

    /// Which opening is on screen, so that a late word about the rows of another one is dropped.
    pub fn opening(&self) -> Option<u64> {
        self.open.then_some(self.opening)
    }

    /// Takes the row `id` of the open menu out of use where it stands: it keeps its height, is drawn faint, and says
    /// `why` in a tooltip.
    pub fn bar(&mut self, id: impl Into<SharedString>, why: impl Into<SharedString>, cx: &mut Context<Self>) {
        let Some(shown) = self.shown.as_mut().filter(|_| self.open) else { return };
        let id = id.into();
        shown.barred.push((id, why.into()));
        if shown.cursor.is_some_and(|at| !shown.pickable().get(at).copied().unwrap_or(false)) {
            shown.cursor = step(&shown.pickable(), shown.cursor, Step::Next);
        }
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The words over the rows of the open menu, as they are drawn.
    pub fn heading(&self) -> Option<SharedString> {
        let shown = self.shown.as_ref().filter(|_| self.open)?;
        shown.entries.iter().find_map(|entry| match entry {
            MenuEntry::Heading(words) => Some(words.clone()),
            _ => None,
        })
    }

    /// Opens at `at` (window coordinates). `on_pick` gets the id of the picked item, after the focus is back where it
    /// was. Does nothing while the window bars overlays or with no rows.
    pub fn open(
        &mut self,
        at: Point<Pixels>,
        entries: Vec<MenuEntry>,
        on_pick: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if overlays::barred(window, cx) || entries.is_empty() {
            return;
        }
        // Opened again while open: the way back stays the first one.
        let back = match (self.open, self.shown.take()) {
            (true, Some(shown)) => shown.back,
            _ => window.focused(cx),
        };
        // A heading is a name from outside: nothing hidden in it may lay it over rows or turn it round.
        let plain = |entry| match entry {
            MenuEntry::Heading(words) => MenuEntry::Heading(shown_file_name(&words).into()),
            other => other,
        };
        let entries: Vec<MenuEntry> = entries.into_iter().map(plain).collect();
        let pickable: Vec<bool> = entries.iter().map(MenuEntry::pickable).collect();
        // From the keyboard the first row is marked at once; a pointer marks its own.
        let cursor = window.last_input_was_keyboard().then(|| step(&pickable, None, Step::First)).flatten();
        self.morph = Morph::lasting(Opening::SURFACE);
        self.scroll = ScrollHandle::new();
        let epoch = overlays::epoch(window, cx);
        let barred = Vec::new();
        self.shown = Some(Shown { at, entries: Rc::new(entries), on_pick: Rc::new(on_pick), cursor, barred, back, epoch });
        self.opening += 1;
        self.open = true;
        window.focus(&self.focus, cx);
        overlays::hold_menu(&self.focus, window, cx);
        // Opened from a mouse press: whatever was pressed must not take the focus back.
        window.prevent_default();
        cx.notify();
    }

    /// Closes with its animation and gives the focus back.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.open, false) {
            return;
        }
        if self.focus.is_focused(window) {
            if let Some(back) = self.shown.as_ref().and_then(|shown| shown.back.clone()) {
                window.focus(&back, cx);
            }
        }
        cx.notify();
    }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let Some(shown) = &self.shown else { return };
        let Some(MenuEntry::Item(item)) = shown.entries.get(at).filter(|_| shown.pickable().get(at) == Some(&true)) else { return };
        let (id, on_pick) = (item.id.clone(), shown.on_pick.clone());
        self.close(window, cx);
        // Deferred: the caller's handler may update the view that draws this menu, or open a dialog.
        window.defer(cx, move |window, cx| on_pick(&id, window, cx));
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shown) = &mut self.shown else { return };
        let way = match event.keystroke.key.as_str() {
            "down" => Step::Next,
            "up" => Step::Previous,
            "home" => Step::First,
            "end" => Step::Last,
            "escape" | "tab" => {
                cx.stop_propagation();
                return self.close(window, cx);
            }
            "enter" | "space" => {
                cx.stop_propagation();
                if let Some(at) = shown.cursor {
                    self.pick(at, window, cx);
                }
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let pickable = shown.pickable();
        shown.cursor = step(&pickable, shown.cursor, way);
        if let Some(at) = shown.cursor {
            self.scroll.scroll_to_item(at);
        }
        cx.notify();
    }

    fn row(&self, at: usize, item: &MenuItem, cursor: bool, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let muted = t.fg_muted;
        // The danger colour of a destructive row; its words and icon say what it does, not the colour alone.
        let (ink, icon_ink) = if item.destructive { (t.status_danger, t.status_danger) } else { (t.fg, t.icon_muted) };
        let barred = self.shown.as_ref().and_then(|shown| shown.why_barred(&item.id));
        let enabled = item.disabled.is_none() && barred.is_none();
        let words = div()
            .flex_1()
            .min_w_0()
            .child(div().truncate().text_color(if enabled { ink } else { muted }).child(item.label.clone()))
            .when_some(item.disabled.clone(), |el, why| el.child(div().truncate().text_size(px(TEXT_SM)).text_color(muted).child(why)));
        let face = h_flex()
            .w_full()
            .items_center()
            .gap(px(PANEL_GAP))
            .child(
                div().w(px(ICON_MD)).flex_shrink_0().when_some(item.icon, |el, icon| {
                    el.child(lucide(icon, ICON_MD, cx).text_color(if enabled { icon_ink } else { muted }))
                }),
            )
            .child(words)
            .when_some(item.hint.clone(), |el, hint| el.child(div().flex_shrink_0().text_size(px(TEXT_SM)).text_color(muted).child(hint)));
        let mut spoken = item.label.to_string();
        for part in item.disabled.iter().chain(item.hint.iter()).chain(barred.iter()) {
            spoken.push_str(", ");
            spoken.push_str(part);
        }
        panel_row(("context-menu", at), spoken, height, cursor, enabled, face, cx)
            .when_some(barred, |row, why| row.tooltip(why))
            .tab_stop(false)
            .on_click(cx.listener(move |this, _, window, cx| this.pick(at, window, cx)))
            .into_any_element()
    }
}

impl Render for ContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stale = self.shown.as_ref().is_some_and(|shown| shown.epoch != overlays::epoch(window, cx)) || overlays::barred(window, cx);
        if stale {
            let back = self.shown.take().and_then(|shown| shown.back);
            self.open = false;
            // Under a gate the focus is the gate's to place.
            if let Some(back) = back.filter(|_| self.focus.is_focused(window) && !overlays::barred(window, cx)) {
                window.defer(cx, move |window, cx| window.focus(&back, cx));
            }
        }
        // The keyboard went elsewhere: the menu goes with it.
        if self.open && !self.focus.is_focused(window) {
            self.open = false;
            cx.notify();
        }
        let u = self.morph.progress(self.open, window, cx);
        if !self.open && u <= 0.0 {
            self.shown = None;
        }
        let Some(shown) = &self.shown else { return div().into_any_element() };
        let (entries, cursor, at) = (shown.entries.clone(), shown.cursor, shown.at);
        let viewport = window.viewport_size();
        let natural = px(menu_height(&entries));
        let (corner, height) = place(
            (at.x.as_f32(), at.y.as_f32()),
            (px(MENU_W).as_f32(), natural.as_f32()),
            (viewport.width.as_f32(), viewport.height.as_f32()),
            px(MARGIN).as_f32(),
        );
        let bounds = Bounds::new(point(screen_px(corner.0), screen_px(corner.1)), size(px(MENU_W), screen_px(height)));
        let shape_u = shape_at(u, cx);
        // It grows out of the point it was opened at.
        let from = Bounds::new(
            point(at.x.clamp(bounds.left(), bounds.right()), at.y.clamp(bounds.top(), bounds.bottom())),
            size(screen_px(0.0), screen_px(0.0)),
        );
        let shape = morph_bounds(from, bounds, shape_u);
        let t = Tokens::of(cx);
        let (surface, line, lift) = (t.panel_fill, t.border_subtle, panel_shadow(u, cx));
        let eased = crate::morph::ease_in_out(shape_u);
        let radius = px(RADIUS_CONTROL) * (1.0 - eased) + px(RADIUS_PANEL) * eased;
        let rows: Vec<AnyElement> = entries
            .iter()
            .enumerate()
            .map(|(ix, entry)| match entry {
                MenuEntry::Separator => div()
                    .h(px(SEPARATOR_H))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px(px(PANEL_PAD))
                    .child(div().h(screen_px(1.0)).w_full().bg(line))
                    .into_any_element(),
                MenuEntry::Item(item) => self.row(ix, item, cursor == Some(ix), entry.height(), cx),
                MenuEntry::Heading(words) => div()
                    .h(px(entry.height()))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .px(px(PANEL_INSET))
                    .text_size(px(TEXT_SM))
                    .text_color(Tokens::of(cx).fg_muted)
                    .child(div().w_full().whitespace_nowrap().overflow_hidden().text_ellipsis_start().child(words.clone()))
                    .into_any_element(),
            })
            .collect();
        let list = div()
            .id("context-menu-list")
            .absolute()
            .left(bounds.origin.x - shape.origin.x)
            .top(bounds.origin.y - shape.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .p(px(PANEL_PAD))
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .opacity(content_alpha(u, cx))
            .children(rows);
        let menu = div()
            .id("context-menu")
            .role(gpui::accesskit::Role::Menu)
            .absolute()
            .left(shape.origin.x)
            .top(shape.origin.y)
            .w(shape.size.width)
            .h(shape.size.height)
            .rounded(radius)
            .bg(surface)
            .shadow(vec![lift])
            .opacity(surface_alpha(u, cx))
            .overflow_hidden()
            .track_focus(&self.focus)
            .when(self.open, |el| el.occlude().on_key_down(cx.listener(Self::key)))
            .child(list);
        // While open, a layer over the whole window takes the press that closes it.
        let layer = div()
            .id("context-menu-layer")
            .relative()
            .w(viewport.width)
            .h(viewport.height)
            .when(self.open, |el| {
                el.occlude().on_any_mouse_down(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close(window, cx);
                }))
            })
            .child(menu.on_any_mouse_down(|_, _, cx| cx.stop_propagation()));
        deferred(anchored().position(point(screen_px(0.0), screen_px(0.0))).child(layer)).with_priority(PRIORITY).into_any_element()
    }
}
