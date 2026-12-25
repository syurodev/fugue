//! The slot grid on its way from one layout to the next (FUG-634): a split grows from its edge, a close folds into
//! its neighbours, a move, a preset or a drop carries the slots to their places and a maximize grows one over the rest.
//! The model changes at once and only the drawn rectangles follow (`grid_geometry.rs`); at rest the grid is the flex
//! layout of `grid_view.rs` again. Only the pointer's paths call `travel`, so a change from the keyboard or the Command
//! Palette is instant, and it ends whatever was still moving.
//!
//! The sidebar moves with them (FUG-639): the area right of the rail is the stage, the sidebar keeps its own width in it
//! and is clipped at its left edge, and the grid's room is the rest. A slot change and a sidebar change share the one
//! movement, so either of them takes both on from where they are drawn.
//!
//! A slot's body is laid out at the width it ends at, so its text wraps once. In a slot that stays, the body is as tall
//! as the frame that moves over it, as under a gutter drag; a new or closed slot keeps its whole size and is clipped. A
//! closed slot keeps what it drew until it has folded away: it takes no pointer, no focus and no drop, and the vault gate drops it.

use std::cell::Cell;
use std::rc::Rc;

use fugue_module_session::{Composer, SubagentsSlotView, TranscriptView, READING_COLUMN};
use fugue_store::{Slot, SlotId, SlotKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, SharedString, Task, Window};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{px, screen_px, Travel, GUTTER};

use crate::frame::{AppFrame, SlotFocus};
use crate::grid_geometry::{body_left, current, on_device, Change, Moving, Rect, Shown, Side, Stand};
use crate::grid_view::GAP;
use crate::sidebar::sidebar_width;
use crate::slot::{self, SlotCaps, SlotHeader, HEADER_H};

pub(crate) type SlotMotion = Moving<Clock, Kept>;

/// The one clock of a movement, and what ends the movement when no frame is drawn to do it.
pub(crate) struct Clock {
    travel: Travel,
    /// Set by every frame of the movement; the first span has it from the start.
    drew: Rc<Cell<bool>>,
    _expiry: Task<()>,
}

/// The island's border on each side: GPUI's `border_1`, which the text size does not scale.
const BORDER: f32 = 1.0;

/// What a closed slot draws while it folds away, taken before the change that closed it.
pub(crate) struct Kept {
    slot: Slot,
    icon: Lucide,
    title: SharedString,
    subtitle: SharedString,
    caps: SlotCaps,
    content: Content,
    /// The rectangle its body was laid out at, which it keeps.
    laid: Rect,
    /// Set once it is closed: focus that finds its way into it is dropped.
    deaf: Option<SlotFocus>,
}

enum Content {
    Session {
        id: String,
        transcript: Entity<TranscriptView>,
        composer: Entity<Composer>,
    },
    Draft {
        workspace: String,
    },
    Subagents(Option<Entity<SubagentsSlotView>>),
    /// The view its kind names: one entity of the window, or a placeholder.
    Module,
}

/// How a body sits in the frame that moves over it: as wide as `laid`, placed across it by `body_left`, so only its
/// empty margin or its right side is cut off while the room is on its way.
#[derive(Clone, Copy)]
pub(crate) struct Fit {
    laid: Rect,
    now: Rect,
    height: Height,
    session: bool,
    /// All it shows stands in its middle (an Empty slot), so its middle stays in the middle of the frame.
    centred: bool,
    scale: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Height {
    /// The frame's, at each step.
    Frames,
    /// The one `laid` gives, held to the frame's top.
    Top,
    /// The same, held to its bottom (a Session, so its composer stays put).
    Bottom,
}

impl Fit {
    fn new(laid: Rect, now: Rect, whole: bool, session: bool, scale: f32) -> Self {
        let height = match (whole, session) {
            (false, _) => Height::Frames,
            (true, false) => Height::Top,
            (true, true) => Height::Bottom,
        };
        Self { laid, now, height, session, centred: false, scale }
    }

    fn of_kind(self, kind: SlotKind) -> Self {
        Self { centred: kind == SlotKind::Empty, ..self }
    }

    pub(crate) fn body(self, body: AnyElement) -> AnyElement {
        // As the layout engine gives them: a stroke is at least one device pixel, and lengths land on whole ones.
        let border = on_device(BORDER, self.scale).max(1.0 / self.scale);
        let width = (self.laid.w - 2.0 * border).max(0.0);
        let height = (self.laid.h - 2.0 * border - on_device(f32::from(px(HEADER_H)), self.scale)).max(0.0);
        // Only the Session says how wide its rows get. The list's gutters count as part of its column: the widest row
        // keeps them, as it does in a narrow slot.
        let column = self.session.then(|| f32::from(px(READING_COLUMN + 2.0 * GUTTER)));
        // A column of no width: `body_left` then keeps the middle in the middle, whichever way the room goes.
        let column = column.or(self.centred.then_some(0.0));
        let left = body_left(self.now.w - 2.0 * border, width, column);
        let held = div().absolute().flex().flex_col().w(screen_px(width)).left(screen_px(left));
        let held = match self.height {
            Height::Frames => held.top_0().bottom_0(),
            Height::Top => held.top_0().h(screen_px(height)),
            Height::Bottom => held.bottom_0().h(screen_px(height)),
        };
        div().flex_1().min_h_0().relative().overflow_hidden().child(held.child(body)).into_any_element()
    }
}

impl AppFrame {
    /// Makes `change` and, when the pointer asked for it, moves the slots from where they are drawn to their new places.
    /// `lead` is the slot the user acted on.
    pub(crate) fn travel(
        &mut self,
        pointer: bool,
        lead: SlotId,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        if !pointer || cx.reduce_motion() || self.gated(cx) || self.area_bounds.get().size.width <= screen_px(0.0) {
            change(self, cx);
            return;
        }
        let (before, gap) = (self.grid.columns().to_vec(), f32::from(px(GAP)));
        let before_stand = self.stand(window);
        let kept = self.grid.slots().into_iter().filter_map(|slot| {
            let laid = before_stand.rects.iter().find(|(id, _)| *id == slot.id)?.1;
            Some((slot.id, self.keep(slot, laid, cx)))
        });
        let kept: Vec<_> = kept.collect();
        change(self, cx);
        let after_stand = self.stand(window);
        if after_stand == before_stand {
            return;
        }
        current(&mut self.slot_motion, false, &before_stand);
        let previous = self.slot_motion.take();
        let change = Change { before: &before, before_stand: &before_stand, after: self.grid.columns(), after_stand, gap, lead };
        let mut moving = Moving::new(Self::clock(window, cx), previous, change, kept);
        self.silence(&mut moving, window, cx);
        // A sidebar on its way out is still drawn, so the keyboard is taken here too; `sidebar_focus` keeps it out.
        if !self.sidebar_open && self.sidebar_focus.contains_focused(window, cx) {
            window.blur(cx);
        }
        self.slot_motion = Some(moving);
    }

    /// `travel` for a button, which the keyboard works too: that change stays instant. The active slot leads.
    pub(crate) fn travel_press(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Self, &mut Context<Self>)) {
        let pointer = !window.last_input_was_keyboard();
        let lead = self.grid.active();
        self.travel(pointer, lead, window, cx, change);
    }

    /// Where the model has the slots in the area as it was last laid out, beside the sidebar when it is open. Both widths
    /// come from the area, which the sidebar does not resize, so the grid's final width is known on the first frame.
    pub(crate) fn stand(&self, window: &Window) -> Stand {
        let size = self.area_bounds.get().size;
        let (width, height, gap) = (f32::from(size.width), f32::from(size.height), f32::from(px(GAP)));
        let left = if self.sidebar_open { sidebar_room(window) } else { 0.0 };
        Stand::of(self.grid.columns(), self.grid.maximized(), width - left, height, gap, window.scale_factor()).beside(left)
    }

    /// A hidden window draws no frame, and nothing of a closed slot may wait for one: a movement that has drawn nothing
    /// for a whole span of its own is dropped. One that draws late is left to its clock, and no frame is asked for.
    fn clock(window: &mut Window, cx: &mut Context<Self>) -> Clock {
        let drew = Rc::new(Cell::new(true));
        let seen = drew.clone();
        let expiry = cx.spawn_in(window, async move |this, cx| {
            while seen.replace(false) {
                cx.background_executor().timer(Travel::SPAN).await;
            }
            this.update(cx, |this, _| this.slot_motion = None).ok();
        });
        Clock { travel: Travel::default(), drew, _expiry: expiry }
    }

    fn keep(&self, slot: Slot, laid: Rect, cx: &App) -> Kept {
        let header = self.slot_header(slot, cx);
        let content = match slot.kind {
            SlotKind::Session if self.draft_slot == Some(slot.id) => Content::Draft { workspace: self.draft_workspace_name(cx) },
            SlotKind::Session => match (self.grid.session_in(slot.id), self.slot_views(slot.id)) {
                (Some(id), Some(views)) => {
                    Content::Session { id: id.to_owned(), transcript: views.transcript.clone(), composer: views.composer.clone() }
                }
                _ => Content::Module,
            },
            SlotKind::Subagents => {
                let views = self.subagents_session.as_deref().and_then(|id| self.session_views.get(id));
                Content::Subagents(views.map(|views| views.subagents.clone()))
            }
            _ => Content::Module,
        };
        Kept {
            slot,
            icon: header.icon,
            title: header.title,
            subtitle: header.subtitle,
            caps: SlotCaps::of(&self.grid, slot.id),
            content,
            laid,
            deaf: None,
        }
    }

    /// Cuts the slots this change closed off from the keyboard and from their stores. The ones it fades behind a
    /// maximized slot lose the keyboard in `render_area`, as on every other path.
    fn silence(&mut self, moving: &mut SlotMotion, window: &mut Window, cx: &mut Context<Self>) {
        for piece in &mut moving.pieces {
            let Some((_, kept)) = piece.gone.as_mut() else { continue };
            if kept.deaf.is_some() {
                continue;
            }
            // The slot is still drawn while it folds, so the keyboard is taken here; `recover_focus` then moves it on.
            if self.slot_holds_focus(piece.id, window, cx) {
                window.blur(cx);
            }
            let handle = cx.focus_handle();
            let _subscription = cx.on_focus_in(&handle, window, |_, window, cx| window.blur(cx));
            kept.deaf = Some(SlotFocus { handle, _subscription });
            if let Content::Session { id, composer, .. } = &kept.content {
                if !self.grid.shown_sessions().contains(id) {
                    composer.update(cx, |composer, cx| composer.retire(cx));
                }
            }
        }
    }

    /// The grid while a change is on its way; `None` at rest, which the caller draws as ever.
    pub(crate) fn render_moving(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let gap = f32::from(px(GAP));
        let stand = self.stand(window);
        current(&mut self.slot_motion, false, &stand)?;
        // Taken out while it draws; dropped, with all it kept, once it has arrived.
        let mut moving = self.slot_motion.take()?;
        let at = moving.clock.travel.at(window, cx)?;
        moving.clock.drew.set(true);
        moving.drawn = moving.frame(at.place, at.fade, gap);
        moving.side_drawn = moving.side(at.place, at.fade);
        // The clip: what slides left of the area is gone, so the sidebar never shows past the rail.
        let mut stage = div().relative().size_full().overflow_hidden();
        if moving.shows_side() {
            stage = stage.child(self.moving_sidebar(moving.side_drawn, window, cx));
        }
        for (piece, shown) in moving.pieces.iter().zip(&moving.drawn) {
            let element = match &piece.gone {
                Some((_, kept)) => Some(self.closed_slot(kept, shown.rect, window, cx)),
                None => self.grid.slot(piece.id).map(|slot| {
                    let laid = moving.target(piece.id).unwrap_or(shown.rect);
                    let session = self.draft_slot != Some(slot.id) && self.slot_views(slot.id).is_some();
                    let fit = Fit::new(laid, shown.rect, piece.keeps_height(), session, window.scale_factor()).of_kind(slot.kind);
                    self.render_slot(slot, Some(fit), window, cx)
                }),
            };
            let lead = piece.id == moving.lead;
            stage = stage.children(element.map(|element| placed(*shown, element, lead, piece.veiled)));
        }
        self.slot_motion = Some(moving);
        Some(stage.into_any_element())
    }

    /// The sidebar at its own width, its right edge a gap before the grid's left one. On its way out it takes no input.
    fn moving_sidebar(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = on_device(f32::from(sidebar_width(window)), window.scale_factor());
        let sidebar = self.render_sidebar(window, cx).into_any_element();
        div()
            .absolute()
            .flex()
            .flex_col()
            .top_0()
            .bottom_0()
            .left(screen_px(side.left - sidebar_room(window)))
            .w(screen_px(width))
            .opacity(side.alpha)
            .child(sidebar)
            .when(!self.sidebar_open, |el| el.child(div().absolute().inset_0().occlude()))
    }

    /// A closed slot as it folds away: the same island, under a cover that takes every press, wheel and drop.
    fn closed_slot(&mut self, kept: &Kept, now: Rect, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let id: SlotId = kept.slot.id;
        let extra = match &kept.content {
            Content::Session { composer, .. } => fugue_module_session::header_resume(composer, cx),
            _ if kept.slot.kind == SlotKind::Accounts => {
                Some(fugue_module_accounts::refresh_action(self.store.read(cx).accounts(), cx).into_any_element())
            }
            _ => None,
        };
        let header = SlotHeader { icon: kept.icon, title: kept.title.clone(), subtitle: kept.subtitle.clone(), extra, drag: None };
        let session = matches!(kept.content, Content::Session { .. });
        let body = self.closed_body(kept, window, cx);
        let fit = Fit::new(kept.laid, now, true, session, window.scale_factor()).of_kind(kept.slot.kind);
        let body = fit.body(body);
        let island = slot::slot(id, header, kept.caps, body, &cx.entity().downgrade(), cx);
        // The id of the live slot, so what the body keeps by element id (a scroll place) stays.
        let wrapped = div().id(("slot", id.get() as usize)).relative().flex().flex_col().size_full().child(island);
        let wrapped = wrapped.when_some(kept.deaf.as_ref(), |el, deaf| el.track_focus(&deaf.handle));
        wrapped.child(div().absolute().inset_0().occlude()).into_any_element()
    }

    /// What a closed slot held. Nothing when another slot draws it by now: a view is never drawn twice.
    fn closed_body(&mut self, kept: &Kept, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let elsewhere = match &kept.content {
            Content::Session { id, .. } => self.grid.slot_showing(id).is_some(),
            Content::Draft { .. } => self.draft_slot.is_some(),
            _ => !kept.slot.kind.can_repeat() && self.grid.is_open(kept.slot.kind),
        };
        if elsewhere {
            return div().into_any_element();
        }
        match &kept.content {
            Content::Session { transcript, composer, .. } => {
                self.session_column(kept.slot.id, transcript.clone(), composer, window, cx).into_any_element()
            }
            Content::Draft { workspace } => self.draft_body(workspace.clone(), cx).into_any_element(),
            Content::Subagents(Some(view)) => div().flex_1().min_h_0().child(view.clone()).into_any_element(),
            Content::Subagents(None) => div().into_any_element(),
            Content::Module => self.slot_body(kept.slot, window, cx),
        }
    }
}

/// The room the open sidebar takes from the grid: its width and the row's `gap_1` after it (a quarter of a rem, which
/// is not the grid's `GAP`), where the flex layout at rest puts the grid's left edge.
fn sidebar_room(window: &Window) -> f32 {
    let gap = f32::from(window.rem_size()) / 4.0;
    on_device(f32::from(sidebar_width(window)) + gap, window.scale_factor())
}

/// `element` at its rectangle of this frame. The lead takes the pointer from what it passes over, and a veiled slot
/// is under a cover that takes it from the slot itself.
fn placed(shown: Shown, element: AnyElement, lead: bool, veiled: bool) -> impl IntoElement {
    let Rect { x, y, w, h } = shown.rect;
    div()
        .absolute()
        .flex()
        .flex_col()
        .overflow_hidden()
        .left(screen_px(x))
        .top(screen_px(y))
        .w(screen_px(w.max(0.0)))
        .h(screen_px(h.max(0.0)))
        .opacity(shown.alpha)
        .when(lead, |el| el.occlude())
        .child(element)
        .when(veiled, |el| el.child(div().absolute().inset_0().occlude()))
}
