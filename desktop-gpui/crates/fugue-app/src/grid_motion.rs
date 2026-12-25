//! The slot grid on its way from one layout to the next (FUG-634): a split grows from its edge, a close folds into
//! its neighbours, a move, a preset or a drop carries the slots to their places and a maximize grows one over the rest.
//! The model changes at once and only the drawn rectangles follow (`grid_geometry.rs`); at rest the grid is the flex
//! layout of `grid_view.rs` again. Only the pointer's paths call `travel`, so a change from the keyboard or the Command
//! Palette is instant, and it ends whatever was still moving.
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
use crate::grid_geometry::{body_left, current, on_device, Change, Moving, Rect, Shown, Stand};
use crate::grid_view::GAP;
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

/// How a body sits in the frame that moves over it: as wide as `laid` and centred across (`body_left`), so only what
/// is beyond its widest row, or else its right side, is cut off while the room is on its way.
#[derive(Clone, Copy)]
pub(crate) struct Fit {
    laid: Rect,
    now: Rect,
    height: Height,
    session: bool,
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
        Self { laid, now, height, session, scale }
    }

    pub(crate) fn body(self, body: AnyElement) -> AnyElement {
        // As the layout engine gives them: a stroke is at least one device pixel, and lengths land on whole ones.
        let border = on_device(BORDER, self.scale).max(1.0 / self.scale);
        let width = (self.laid.w - 2.0 * border).max(0.0);
        let height = (self.laid.h - 2.0 * border - on_device(f32::from(px(HEADER_H)), self.scale)).max(0.0);
        // Only the Session says how wide its rows get; any other body is taken to fill its width.
        // The list's gutters are not part of the margin: the widest row keeps them, as it does in a narrow slot.
        let slack = if self.session { ((width - f32::from(px(READING_COLUMN + 2.0 * GUTTER))) / 2.0).max(0.0) } else { 0.0 };
        let left = body_left(self.now.w, self.laid.w, slack);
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
        if !pointer || cx.reduce_motion() || self.gated(cx) || self.grid_bounds.get().size.width <= screen_px(0.0) {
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
        self.slot_motion = Some(moving);
    }

    /// Where the model has the slots in the grid as it was last laid out.
    fn stand(&self, window: &Window) -> Stand {
        let size = self.grid_bounds.get().size;
        let (width, height, gap) = (f32::from(size.width), f32::from(size.height), f32::from(px(GAP)));
        Stand::of(self.grid.columns(), self.grid.maximized(), width, height, gap, window.scale_factor())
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

    /// Cuts the slots this change closed off from the keyboard and from their stores, and takes the keyboard out of the
    /// ones it fades.
    fn silence(&mut self, moving: &mut SlotMotion, window: &mut Window, cx: &mut Context<Self>) {
        for piece in &mut moving.pieces {
            if piece.veiled && self.slot_focus.get(&piece.id).is_some_and(|focus| focus.handle.contains_focused(window, cx)) {
                window.blur(cx);
                // On to the active slot, which is in front.
                self.focus_request = true;
            }
            let Some((_, kept)) = piece.gone.as_mut() else { continue };
            if kept.deaf.is_some() {
                continue;
            }
            // Where focus lands today when its slot closes: nowhere.
            if self.slot_focus.get(&piece.id).is_some_and(|focus| focus.handle.contains_focused(window, cx)) {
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
        let mut stage = div().relative().size_full();
        for (piece, shown) in moving.pieces.iter().zip(&moving.drawn) {
            let element = match &piece.gone {
                Some((_, kept)) => Some(self.closed_slot(kept, shown.rect, window, cx)),
                None => self.grid.slot(piece.id).map(|slot| {
                    let laid = moving.target(piece.id).unwrap_or(shown.rect);
                    let session = self.draft_slot != Some(slot.id) && self.slot_views(slot.id).is_some();
                    let fit = Fit::new(laid, shown.rect, piece.keeps_height(), session, window.scale_factor());
                    self.render_slot(slot, Some(fit), window, cx)
                }),
            };
            let lead = piece.id == moving.lead;
            stage = stage.children(element.map(|element| placed(*shown, element, lead, piece.veiled)));
        }
        self.slot_motion = Some(moving);
        Some(stage.into_any_element())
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
        let body = Fit::new(kept.laid, now, true, session, window.scale_factor()).body(body);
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
                self.session_column(kept.slot.id, transcript.clone(), composer, cx).into_any_element()
            }
            Content::Draft { workspace } => self.draft_body(workspace.clone(), cx).into_any_element(),
            Content::Subagents(Some(view)) => div().flex_1().min_h_0().child(view.clone()).into_any_element(),
            Content::Subagents(None) => div().into_any_element(),
            Content::Module => self.slot_body(kept.slot, window, cx),
        }
    }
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
