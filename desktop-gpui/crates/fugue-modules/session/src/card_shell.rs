//! The floating card that grows out of a pill or a sidebar row (FUG-590, FUG-591): its state, the morph, the focus
//! trap, the press outside, Escape, and the focus going back to where it came from. A card view holds a
//! [`CardShell`] and draws its content with `card_parts`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    actions, anchored, canvas, deferred, div, point, AnyElement, App, Bounds, Context, Div, FocusHandle, IntoElement, KeyBinding,
    KeyDownEvent, MouseDownEvent, Pixels, ScrollHandle, SharedString, Window,
};
use gpui_component::FocusTrapElement;

use ui_kit::{morph_bounds, panel_shadow, px, quiet_chip, quiet_chip_hover, ramp, screen_px, Flight, Morph, Tokens, RADIUS_PANEL};

use crate::card_parts::{avatar_place, Layout};
use crate::subagents_header::{avatar, avatar_centre, pill_content, status_mark, Activity, Face, Ring, DOT_INSET, PILL_AVATAR, PILL_RUNS};

actions!(card, [DismissCard]);

const KEY_CONTEXT: &str = "Card";

/// Binds Escape inside a card. It is deeper than the frame's own Escape, so it wins while the card has the focus.
pub fn install(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", DismissCard, Some(KEY_CONTEXT))]);
}

/// The share of the morph over which a closing card's fill goes, where nothing lit is left under it.
const FADE_OUT: f32 = 0.15;

/// How many of its runs or members a pill shows, and whether its mark of activity has room.
#[derive(Clone, Copy)]
pub(crate) struct Room {
    pub(crate) runs: usize,
    pub(crate) mark: bool,
}

impl Default for Room {
    fn default() -> Self {
        Self { runs: PILL_RUNS, mark: true }
    }
}

/// A view that shows a card.
pub(crate) trait CardHost: Sized + 'static {
    fn shell(&self) -> &CardShell;
    fn shell_mut(&mut self) -> &mut CardShell;
}

/// What one card keeps between renders.
pub(crate) struct CardShell {
    pub(crate) open: bool,
    morph: Morph,
    /// The next opening starts from nothing, not from where a card that was closing had got to.
    fresh: bool,
    /// Where the keyboard goes back to: the pill, or the list the row is in.
    anchor_focus: FocusHandle,
    card_focus: FocusHandle,
    /// One per row on the card, so Up, Down and Tab can move between them.
    pub(crate) rows: Vec<FocusHandle>,
    /// The row the keyboard is on, as of this render.
    pub(crate) lit: Option<usize>,
    /// The row the list last scrolled to.
    scrolled_to: Option<usize>,
    pub(crate) scroll: ScrollHandle,
    /// Where the pill or row was last drawn, in the window.
    pub(crate) anchor: Rc<Cell<Bounds<Pixels>>>,
    /// Takes the keyboard at the next render, when the element it belongs to exists.
    focus_next: Option<FocusHandle>,
}

/// What a card draws this frame, over the window.
pub(crate) struct Paint<'a> {
    pub(crate) u: f32,
    pub(crate) layout: Layout,
    /// The corner radius of the pill or row the card grows out of.
    pub(crate) radius: f32,
    /// What stays of the pill or row while the card is still small.
    pub(crate) left_behind: Option<AnyElement>,
    /// The pill's avatars, which fly to their places on the card. Empty for a card grown from a row.
    pub(crate) faces: &'a [Face],
    pub(crate) content: Div,
}

impl CardShell {
    #[cfg(test)]
    pub(crate) fn anchor_focus(&self) -> &FocusHandle {
        &self.anchor_focus
    }

    pub(crate) fn new<T: CardHost>(anchor_focus: FocusHandle, window: &mut Window, cx: &mut Context<T>) -> Self {
        let card_focus = cx.focus_handle();
        // The keyboard going elsewhere (another slot, the palette) leaves no card floating behind it.
        // The anchor taking it is a press on the pill or row, which closes the card itself.
        cx.on_focus_out(&card_focus, window, |this, _, window, cx| {
            if !this.shell().anchor_focus.is_focused(window) {
                this.shell_mut().close(None, cx);
            }
        })
        .detach();
        Self {
            open: false,
            morph: Morph::default(),
            fresh: false,
            anchor_focus,
            card_focus,
            rows: Vec::new(),
            lit: None,
            scrolled_to: None,
            scroll: ScrollHandle::new(),
            anchor: Rc::default(),
            focus_next: None,
        }
    }

    /// The linear progress of the morph. Called on every render, open or not.
    pub(crate) fn progress(&mut self, window: &mut Window, cx: &mut App) -> f32 {
        if std::mem::take(&mut self.fresh) {
            self.morph = Morph::default();
            self.morph.progress(false, window, cx);
        }
        self.morph.progress(self.open, window, cx)
    }

    pub(crate) fn open_card<T: 'static>(&mut self, cx: &mut Context<T>) {
        self.open = true;
        self.scrolled_to = None;
        self.scroll.set_offset(point(px(0.0), px(0.0)));
        self.focus_next = Some(self.card_focus.clone());
        cx.notify();
    }

    /// Makes the next opening grow from its anchor, when the anchor is not the one last used.
    pub(crate) fn start_over(&mut self) {
        self.fresh = true;
    }

    /// With a window the keyboard goes back to the pill or row; without one the focus is going somewhere else anyway.
    pub(crate) fn close<T: 'static>(&mut self, to_anchor: Option<&mut Window>, cx: &mut Context<T>) {
        if !self.open {
            return;
        }
        self.open = false;
        if let Some(window) = to_anchor {
            window.focus(&self.anchor_focus, cx);
        }
        cx.notify();
    }

    /// Takes the card down at once, with no animation, so it does not come back by itself.
    pub(crate) fn shut(&mut self) {
        self.open = false;
        self.morph = Morph::default();
        self.focus_next = None;
    }

    /// The pill or row is about to leave the screen: the card goes at once and leaves no focus request behind. A
    /// keyboard that was in the card goes to `to`, or nowhere when there is nothing left to take it.
    pub(crate) fn lose_anchor(&mut self, to: Option<&FocusHandle>, window: &mut Window, cx: &mut App) {
        let had = self.card_focus.contains_focused(window, cx);
        self.shut();
        if had {
            match to {
                Some(handle) => window.focus(handle, cx),
                None => window.blur(cx),
            }
        }
    }

    /// The keyboard goes back to the pill, which stays on screen while its card is taken down.
    pub(crate) fn back_to_anchor(&mut self, window: &mut Window, cx: &mut App) {
        let anchor = self.anchor_focus.clone();
        self.lose_anchor(Some(&anchor), window, cx);
    }

    /// The keyboard goes back to the anchor at the next render, for a pick made where there is no window at hand.
    pub(crate) fn focus_anchor_next(&mut self) {
        self.focus_next = Some(self.anchor_focus.clone());
    }

    /// The keyboard goes back to the anchor, unless the press was on a control that takes it. A press on bare ground
    /// focuses the slot or the window around the anchor, which is put right once the press has been handled.
    fn pressed_outside<T: 'static>(&mut self, window: &mut Window, cx: &mut Context<T>) {
        self.close(Some(window), cx);
        let anchor = self.anchor_focus.clone();
        window.defer(cx, move |window, cx| {
            if window.focused(cx).is_some_and(|focused| focused.contains(&anchor, window)) {
                window.focus(&anchor, cx);
            }
        });
    }

    /// The row that has the keyboard, itself or on a button of it.
    fn focused_row(&self, window: &Window, cx: &App) -> Option<usize> {
        self.rows.iter().position(|handle| handle.contains_focused(window, cx))
    }

    fn on_key<T: CardHost>(this: &mut T, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<T>) {
        let shell = this.shell();
        if event.keystroke.modifiers.modified() || shell.rows.is_empty() {
            return;
        }
        let last = shell.rows.len() - 1;
        let next = match (event.keystroke.key.as_str(), shell.focused_row(window, cx)) {
            ("down", Some(ix)) => (ix + 1).min(last),
            ("up", Some(ix)) => ix.saturating_sub(1),
            ("down" | "home", _) => 0,
            ("up" | "end", _) => last,
            _ => return,
        };
        cx.stop_propagation();
        window.focus(&shell.rows[next], cx);
        cx.notify();
    }

    /// Once per render: the rows' focus handles (`count` of them while the card is out), a pending focus, and the
    /// list following Tab, which moves the focus without asking.
    pub(crate) fn sync(&mut self, count: Option<usize>, window: &mut Window, cx: &mut App) {
        if let Some(count) = count {
            self.rows.resize_with(count, || cx.focus_handle());
        }
        if let Some(handle) = self.focus_next.take() {
            window.focus(&handle, cx);
        }
        let focused = self.focused_row(window, cx);
        self.lit = focused;
        if let Some(ix) = focused.filter(|ix| self.scrolled_to != Some(*ix)) {
            self.scroll.scroll_to_item(ix);
        }
        self.scrolled_to = focused;
    }

    /// The card over the window: the growing surface, what stays of its anchor, and the avatars in flight.
    pub(crate) fn overlay<T: CardHost>(&self, paint: Paint, window: &Window, cx: &mut Context<T>) -> impl IntoElement {
        let Paint { u, layout, radius, left_behind, faces, content } = paint;
        let bounds = layout.bounds;
        let anchor = self.anchor.get();
        let viewport = window.viewport_size();
        let shell = morph_bounds(anchor, bounds, u);
        let radius = {
            let t = ui_kit::ease_in_out(u);
            px(radius * (1.0 - t) + RADIUS_PANEL * t)
        };
        let t = Tokens::of(cx);
        let (panel, canvas_bg) = (t.panel_fill, t.canvas_bg);
        let lift = panel_shadow(u, cx);
        let hovered = anchor.contains(&window.mouse_position());
        // Over a chip that is lit the surface takes its place at once; over bare ground it dissolves as it lands.
        let lit = self.open || hovered;
        let fill = if lit { panel } else { panel.opacity(ramp(u, 0.0, FADE_OUT)) };
        // The content is laid out once, at its final place, and the growing surface only uncovers it.
        let content = div()
            .absolute()
            .left(bounds.origin.x - shell.origin.x)
            .top(bounds.origin.y - shell.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .child(content);
        // Where the anchor lies under the card's footer, a press on it closes the card again.
        let covers = layout.covers(anchor);
        let again = (self.open && covers && anchor.origin.y >= bounds.bottom() - px(layout.foot)).then(|| {
            div()
                .id("card-anchor-again")
                .absolute()
                .left(anchor.origin.x - shell.origin.x)
                .top(anchor.origin.y - shell.origin.y)
                .w(anchor.size.width)
                .h(anchor.size.height)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.shell_mut().close(Some(window), cx)))
        });
        let surface = div()
            .absolute()
            .left(shell.origin.x)
            .top(shell.origin.y)
            .w(shell.size.width)
            .h(shell.size.height)
            .rounded(radius)
            .bg(fill)
            .shadow(vec![lift])
            .overflow_hidden()
            .occlude()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &DismissCard, window, cx| this.shell_mut().close(Some(window), cx)))
            .on_key_down(cx.listener(Self::on_key))
            .when(self.open, |el| {
                el.on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    // A press on the anchor in view is left to the pill or row, which closes the card.
                    if !this.shell().anchor.get().contains(&event.position) {
                        this.shell_mut().pressed_outside(window, cx);
                    }
                }))
            })
            .child(content)
            .children(again)
            .focus_trap("card", &self.card_focus);
        let left_behind = left_behind.filter(|_| (covers || !faces.is_empty()) && u < 0.3).map(|left| {
            div()
                .absolute()
                .left(anchor.origin.x)
                .top(anchor.origin.y)
                .w(anchor.size.width)
                .h(anchor.size.height)
                .opacity(1.0 - ramp(u, 0.0, 0.3))
                .child(left)
        });
        // Settled, each row draws its own avatar, so that it scrolls with the row.
        let mut flyers = Vec::new();
        // The status dots go over every avatar, as they do on the pill, where the next one would cover them.
        let mut dots = Vec::new();
        for (ix, face) in faces.iter().enumerate().filter(|_| u < 1.0) {
            let flight = Flight::at(u, ix);
            let (to, size) = avatar_place(ix, bounds, self.scroll.offset().y);
            let centre = flight.point(avatar_centre(anchor, ix), to);
            let diameter = px(PILL_AVATAR + (size - PILL_AVATAR) * flight.t);
            let (left, top) = (centre.x - diameter / 2.0, centre.y - diameter / 2.0);
            // The ring has the colour of the surface under the avatar, from the row's to the card's.
            let ring = Ring::flat(canvas_bg.blend(fill));
            flyers.push(div().absolute().left(left).top(top).child(avatar(face, diameter, 0.0, &ring, cx)));
            let inset = diameter - px(DOT_INSET);
            dots.extend(status_mark(face, 1.0 - ramp(u, 0.0, 0.3), &ring, cx).map(|dot| dot.left(left + inset).top(top + inset)));
        }
        let layer =
            div().relative().w(viewport.width).h(viewport.height).child(surface).children(flyers).children(left_behind).children(dots);
        deferred(anchored().position(point(screen_px(0.0), screen_px(0.0))).child(layer)).with_priority(1)
    }

    /// A pill in the composer's quiet row: a chip of that row. It records where it was drawn; while the card is over it,
    /// it keeps its room and is not seen.
    pub(crate) fn pill<T: CardHost>(&self, pill: Pill<T>, cx: &mut Context<T>) -> impl IntoElement {
        // A pill that is not seen animates nothing: it only keeps the room.
        let activity = match (pill.mark, pill.shown) {
            (false, _) => Activity::Idle,
            (true, true) => Activity::moving(pill.busy),
            (true, false) => Activity::at_rest(pill.busy),
        };
        let t = Tokens::of(cx);
        let ring = Ring {
            rest: Some(if self.open { t.composer_hover } else { t.canvas_bg }),
            hover: Some((pill.id.into(), quiet_chip_hover(cx))),
        };
        let tip = pill.tooltip;
        let this = cx.weak_entity();
        let toggle = pill.toggle;
        let trigger = quiet_chip(pill.id, pill.label, self.open, cx)
            .px(px(0.0))
            .track_focus(&self.anchor_focus)
            .when(!self.open, |el| el.tooltip(tip))
            .child(pill_content(pill.faces, pill.more, true, activity, &ring, cx))
            .on_click(move |_, window, cx| {
                this.update(cx, |this, cx| toggle(this, window, cx)).ok();
            });
        let (bounds, open, id) = (self.anchor.clone(), self.open, cx.entity_id());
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
        div().relative().flex_shrink_0().group(pill.id).when(!pill.shown, |el| el.opacity(0.0)).child(trigger).child(measure)
    }

    /// The press on the pill: the card opens, or closes and gives the keyboard back.
    pub(crate) fn toggle<T: 'static>(&mut self, window: &mut Window, cx: &mut Context<T>) {
        if self.open {
            self.close(Some(window), cx);
        } else {
            self.open_card(cx);
        }
    }
}

/// What a pill shows and does.
pub(crate) struct Pill<'a, T> {
    pub(crate) id: &'static str,
    pub(crate) label: SharedString,
    pub(crate) tooltip: SharedString,
    pub(crate) faces: &'a [Face],
    /// The agents with no avatar on the pill.
    pub(crate) more: usize,
    /// Something behind the pill is at work.
    pub(crate) busy: bool,
    /// The row has room for the mark of activity.
    pub(crate) mark: bool,
    pub(crate) shown: bool,
    pub(crate) toggle: fn(&mut T, &mut Window, &mut Context<T>),
}

/// The focus handle of a pill.
pub(crate) fn pill_focus(cx: &mut App) -> FocusHandle {
    cx.focus_handle().tab_stop(true)
}
