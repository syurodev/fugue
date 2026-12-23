//! The subagent card (FUG-590): a press on the pill in the composer header grows it into a floating card that lists
//! the session's runs, and only a press on a run, or on the card's title, opens the Subagents slot. The card is
//! drawn above the window's content and stays inside the window; `subagent_card_parts` draws what is on it.

use std::cell::Cell;
use std::rc::Rc;

use fugue_store::{SessionStore, SubagentsStore};
use gpui::prelude::*;
use gpui::{
    actions, anchored, canvas, deferred, div, point, App, BoxShadow, Context, Entity, FocusHandle, IntoElement, KeyBinding, KeyDownEvent,
    Pixels, Render, ScrollHandle, SharedString, Window,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::FocusTrapElement;

use ui_kit::{morph_bounds, pressable, px, ramp, screen_px, Flight, Morph, Tokens, RADIUS_CARD};

use crate::subagent_card_parts::{layout, Card, Frame, Layout};
use crate::subagents_header::{avatar, avatar_centre, pill_content, PILL_AVATAR, PILL_H};

actions!(subagent_card, [DismissSubagentCard]);

const KEY_CONTEXT: &str = "SubagentCard";

/// Binds Escape inside the card. It is deeper than the frame's own Escape, so it wins while the card has the focus.
pub fn install(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", DismissSubagentCard, Some(KEY_CONTEXT))]);
}

/// The pill and its card, for one session in one window.
pub struct SubagentCard {
    pub(crate) store: Entity<SubagentsStore>,
    sessions: Entity<SessionStore>,
    session_id: String,
    on_open_slot: Rc<dyn Fn(&mut App)>,
    pub(crate) open: bool,
    morph: Morph,
    pill_focus: FocusHandle,
    card_focus: FocusHandle,
    /// One per row on the card, so Up, Down and Tab can move between them.
    pub(crate) rows: Vec<FocusHandle>,
    /// The row the list last scrolled to.
    scrolled_to: Option<usize>,
    pub(crate) scroll: ScrollHandle,
    /// Where the pill was last drawn, in the window.
    pill_bounds: Rc<Cell<gpui::Bounds<Pixels>>>,
    /// Takes the keyboard at the next render, when the element it belongs to exists.
    focus_next: Option<FocusHandle>,
    was_locked: bool,
}

impl SubagentCard {
    pub fn new(
        store: Entity<SubagentsStore>,
        sessions: Entity<SessionStore>,
        session_id: String,
        on_open_slot: impl Fn(&mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&store, |this, store, cx| {
            // A vault that locks, or a list that empties, takes the card down at once, so it does not come back by itself.
            let state = store.read(cx).state();
            let (locked, empty) = (state.locked(), state.list().total <= 0);
            if empty || (locked && !this.was_locked) {
                this.open = false;
                this.morph = Morph::default();
            }
            this.was_locked = locked;
            cx.notify();
        })
        .detach();
        let card_focus = cx.focus_handle();
        // The keyboard going elsewhere (another slot, the palette) leaves no card floating behind it.
        cx.on_focus_out(&card_focus, window, |this, _, _, cx| this.close(None, cx)).detach();
        Self {
            was_locked: store.read(cx).state().locked(),
            store,
            sessions,
            session_id,
            on_open_slot: Rc::new(on_open_slot),
            open: false,
            morph: Morph::default(),
            pill_focus: cx.focus_handle().tab_stop(true),
            card_focus,
            rows: Vec::new(),
            scrolled_to: None,
            scroll: ScrollHandle::new(),
            pill_bounds: Rc::default(),
            focus_next: None,
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.close(None, cx);
            return;
        }
        self.open = true;
        self.scrolled_to = None;
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.focus_next = Some(self.card_focus.clone());
        cx.notify();
    }

    /// With a window the keyboard goes back to the pill; without one the focus is going somewhere else anyway.
    pub(crate) fn close(&mut self, to_pill: Option<&mut Window>, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        if let Some(window) = to_pill {
            window.focus(&self.pill_focus, cx);
        }
        cx.notify();
    }

    /// The keyboard goes back to the pill, unless the press was on a control that takes it. A press on bare ground
    /// focuses the slot or the window around the pill, which is put right once the press has been handled.
    fn pressed_outside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close(Some(window), cx);
        let pill = self.pill_focus.clone();
        window.defer(cx, move |window, cx| {
            if window.focused(cx).is_some_and(|focused| focused.contains(&pill, window)) {
                window.focus(&pill, cx);
            }
        });
    }

    /// The card's title: the slot, on its list. A card on its way out takes no press.
    pub(crate) fn open_list(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.close(None, cx);
        self.store.update(cx, |store, cx| store.back_to_list(cx));
        (self.on_open_slot)(cx);
    }

    /// A row: the slot, drilled into that run.
    pub(crate) fn open_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.close(None, cx);
        self.store.update(cx, |store, cx| store.open_run(run_id, cx));
        (self.on_open_slot)(cx);
    }

    fn focused_row(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|handle| handle.is_focused(window))
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() || self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let next = match (event.keystroke.key.as_str(), self.focused_row(window)) {
            ("down", Some(ix)) => (ix + 1).min(last),
            ("up", Some(ix)) => ix.saturating_sub(1),
            ("down" | "home", _) => 0,
            ("up" | "end", _) => last,
            _ => return,
        };
        cx.stop_propagation();
        window.focus(&self.rows[next], cx);
        cx.notify();
    }

    /// The card over the window: the growing surface, what stays of the pill, and the avatars in flight.
    fn overlay(&mut self, u: f32, card: &Card, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pill = self.pill_bounds.get();
        let viewport = window.viewport_size();
        let Layout { bounds, foot } = layout(card, pill, viewport);
        let shell = morph_bounds(pill, bounds, u);
        let radius = {
            let t = ui_kit::ease_in_out(u);
            px(PILL_H / 2.0 * (1.0 - t) + RADIUS_CARD * t)
        };
        let t = Tokens::of(cx);
        let (surface, border, mut shade) = (t.surface_base, t.border_subtle, t.shadow);
        shade.a *= u;
        let lift = BoxShadow { color: shade, offset: point(px(0.0), px(8.0)), blur_radius: px(30.0), spread_radius: px(0.0), inset: false };
        // The content is laid out once, at its final place, and the growing surface only uncovers it.
        let edge = screen_px(1.0);
        let content = div()
            .absolute()
            .left(bounds.origin.x - shell.origin.x - edge)
            .top(bounds.origin.y - shell.origin.y - edge)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .child(self.body(card, Frame { u, bounds, foot }, cx));
        let again = (self.open && pill.origin.y >= bounds.bottom() - px(foot)).then(|| {
            div()
                .id("subagent-card-pill-again")
                .absolute()
                .left(pill.origin.x - shell.origin.x - edge)
                .top(pill.origin.y - shell.origin.y - edge)
                .w(pill.size.width)
                .h(pill.size.height)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.close(Some(window), cx)))
        });
        let surface = div()
            .absolute()
            .left(shell.origin.x)
            .top(shell.origin.y)
            .w(shell.size.width)
            .h(shell.size.height)
            .rounded(radius)
            .bg(surface)
            .border_1()
            .border_color(border)
            .shadow(vec![lift])
            .overflow_hidden()
            .occlude()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &DismissSubagentCard, window, cx| this.close(Some(window), cx)))
            .on_key_down(cx.listener(Self::on_key))
            .when(self.open, |el| el.on_mouse_down_out(cx.listener(|this, _, window, cx| this.pressed_outside(window, cx))))
            .child(content)
            .children(again)
            .focus_trap("subagent-card", &self.card_focus);
        let left_behind = (u < 0.3).then(|| {
            div()
                .absolute()
                .left(pill.origin.x)
                .top(pill.origin.y)
                .w(pill.size.width)
                .h(pill.size.height)
                .opacity(1.0 - ramp(u, 0.0, 0.3))
                .child(pill_content(&card.faces, card.overflow.clone(), false, cx))
        });
        // Settled, each row draws its own avatar, so that it scrolls with the row.
        let flyers: Vec<_> = if u < 1.0 {
            card.faces
                .iter()
                .enumerate()
                .map(|(ix, face)| {
                    let flight = Flight::at(u, ix);
                    let (to, size) = card.avatar_place(ix, bounds, self.scroll.offset().y);
                    let centre = flight.point(avatar_centre(pill, ix), to);
                    let diameter = px(PILL_AVATAR + (size - PILL_AVATAR) * flight.t);
                    let half = diameter / 2.0;
                    div().absolute().left(centre.x - half).top(centre.y - half).child(avatar(face, diameter, 1.0 - ramp(u, 0.0, 0.3), cx))
                })
                .collect()
        } else {
            Vec::new()
        };
        let layer = div().relative().w(viewport.width).h(viewport.height).child(surface).children(left_behind).children(flyers);
        deferred(anchored().position(point(screen_px(0.0), screen_px(0.0))).child(layer)).with_priority(1)
    }

    /// The pill in the header's flow. It records where it was drawn; while the card is out it keeps its room and is
    /// not seen.
    fn pill(&self, card: &Card, shown: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Tokens::of(cx);
        let (surface, border) = (t.surface_base, t.border_subtle);
        let tip: SharedString = card.tooltip.clone();
        let trigger = div()
            .id("composer-subagents-button")
            .track_focus(&self.pill_focus)
            .h(px(PILL_H))
            .aria_label(card.label.clone())
            .when(!self.open, |el| el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)))
            .child(pill_content(&card.faces, card.overflow.clone(), true, cx));
        let this = cx.weak_entity();
        let trigger = pressable(
            trigger,
            move |cx| {
                this.update(cx, |this, cx| this.toggle(cx)).ok();
            },
            cx,
        )
        .rounded_full()
        .bg(surface)
        .border_color(border);
        let (bounds, open, id) = (self.pill_bounds.clone(), self.open, cx.entity_id());
        let measure = canvas(
            move |drawn, window, cx| {
                // The card was placed from last frame's pill: draw again if the pill has moved since.
                if bounds.replace(drawn) != drawn && open {
                    window.defer(cx, move |_, cx| cx.notify(id));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div().relative().when(!shown, |el| el.opacity(0.0)).child(trigger).child(measure)
    }
}

impl Render for SubagentCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let u = self.morph.progress(self.open, window, cx);
        // The rows are built only while the card is out.
        let Some(card) = Card::read(&self.store, &self.sessions, &self.session_id, u > 0.0, cx) else {
            self.open = false;
            return div();
        };
        if u > 0.0 {
            let count = card.row_count();
            self.rows.resize_with(count, || cx.focus_handle());
        }
        if let Some(handle) = self.focus_next.take() {
            window.focus(&handle, cx);
        }
        // Tab moves the focus without asking: the list follows it.
        let focused = self.focused_row(window);
        if let Some(ix) = focused.filter(|ix| self.scrolled_to != Some(*ix)) {
            self.scroll.scroll_to_item(ix);
        }
        self.scrolled_to = focused;
        let pill = self.pill(&card, u <= 0.0, cx);
        let overlay = (u > 0.0).then(|| self.overlay(u, &card, window, cx));
        div().flex().child(pill).children(overlay)
    }
}
