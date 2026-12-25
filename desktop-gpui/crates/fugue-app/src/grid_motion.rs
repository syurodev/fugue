//! The slot grid on its way from one layout to the next (FUG-634): a split grows from its edge and a close folds into
//! its neighbours. The model changes at once and only the drawn rectangles follow (`grid_geometry.rs`); at rest the
//! grid is the flex layout of `grid_view.rs` again. Only the pointer's paths call `travel`, so a change from the
//! keyboard or the Command Palette is instant, and it ends whatever was still moving.
//!
//! A slot's body is laid out once, at the size it ends at, and clipped by the frame that moves over it. A closed slot
//! keeps what it drew until it has folded away: it takes no pointer, no focus and no drop, and the vault gate drops it.

use fugue_module_session::{Composer, SubagentsSlotView, TranscriptView};
use fugue_store::{Slot, SlotId, SlotKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, SharedString, Window};
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{px, screen_px, Travel};

use crate::frame::{AppFrame, SlotFocus};
use crate::grid_geometry::{current, slot_rects, Change, Moving, Rect, Shown};
use crate::grid_view::GAP;
use crate::slot::{self, SlotCaps, SlotHeader, HEADER_H};

pub(crate) type SlotMotion = Moving<Travel, Kept>;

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

/// How a body sits in the frame that moves over it: laid out at `laid`, centred across, and held to the bottom (a
/// Session, so its composer stays put) or to the top.
#[derive(Clone, Copy)]
pub(crate) struct Fit {
    laid: Rect,
    now: Rect,
    bottom: bool,
}

impl Fit {
    pub(crate) fn body(self, body: AnyElement) -> AnyElement {
        let width = (self.laid.w - 2.0 * BORDER).max(0.0);
        let height = (self.laid.h - 2.0 * BORDER - f32::from(px(HEADER_H))).max(0.0);
        let held = div().absolute().flex().flex_col().w(screen_px(width)).h(screen_px(height));
        let held = held.left(screen_px(((self.now.w.max(0.0) - self.laid.w) / 2.0).round()));
        let held = if self.bottom { held.bottom_0() } else { held.top_0() };
        div().flex_1().min_h_0().relative().overflow_hidden().child(held.child(body)).into_any_element()
    }
}

impl AppFrame {
    /// Makes `change` and, when the pointer asked for it, moves the slots from where they are drawn to their new places.
    pub(crate) fn travel(
        &mut self,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        let size = self.grid_bounds.get().size;
        let (width, height, gap) = (f32::from(size.width), f32::from(size.height), f32::from(px(GAP)));
        if !pointer || cx.reduce_motion() || self.gated(cx) || self.grid.maximized().is_some() || width <= 0.0 {
            change(self, cx);
            return;
        }
        let (before, scale) = (self.grid.columns().to_vec(), window.scale_factor());
        let before_rects = slot_rects(&before, width, height, gap, scale);
        let kept = self.grid.slots().into_iter().filter_map(|slot| {
            let laid = before_rects.iter().find(|(id, _)| *id == slot.id)?.1;
            Some((slot.id, self.keep(slot, laid, cx)))
        });
        let kept: Vec<_> = kept.collect();
        change(self, cx);
        let after_rects = slot_rects(self.grid.columns(), width, height, gap, scale);
        if self.grid.maximized().is_some() || after_rects == before_rects {
            return;
        }
        current(&mut self.slot_motion, false, &before_rects);
        let previous = self.slot_motion.take();
        let change = Change { before: &before, before_rects: &before_rects, after: self.grid.columns(), after_rects, gap };
        let mut moving = Moving::new(Travel::default(), previous, change, kept);
        self.silence(&mut moving, window, cx);
        self.slot_motion = Some(moving);
    }

    fn keep(&self, slot: Slot, laid: Rect, cx: &App) -> Kept {
        let header = self.slot_header(slot, cx);
        let content = match slot.kind {
            SlotKind::Session if self.draft_slot == Some(slot.id) => {
                let draft = self.window_state.read(cx).draft_composer().read(cx).state().draft();
                Content::Draft { workspace: draft.map(|d| d.workspace_name.clone()).unwrap_or_default() }
            }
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

    /// Cuts the slots this change closed off from the keyboard and from their stores.
    fn silence(&mut self, moving: &mut SlotMotion, window: &mut Window, cx: &mut Context<Self>) {
        for piece in &mut moving.pieces {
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
        let size = self.grid_bounds.get().size;
        let (width, height, gap) = (f32::from(size.width), f32::from(size.height), f32::from(px(GAP)));
        let layout = slot_rects(self.grid.columns(), width, height, gap, window.scale_factor());
        current(&mut self.slot_motion, false, &layout)?;
        // Taken out while it draws; dropped, with all it kept, once it has arrived.
        let mut moving = self.slot_motion.take()?;
        let at = moving.clock.at(window, cx)?;
        moving.drawn = moving.frame(at.place, at.fade, gap);
        let mut stage = div().relative().size_full();
        for (piece, shown) in moving.pieces.iter().zip(&moving.drawn) {
            let element = match &piece.gone {
                Some((_, kept)) => Some(self.closed_slot(kept, shown.rect, window, cx)),
                None => self.grid.slot(piece.id).map(|slot| {
                    let laid = moving.target(piece.id).unwrap_or(shown.rect);
                    let bottom = self.draft_slot != Some(slot.id) && self.slot_views(slot.id).is_some();
                    self.render_slot(slot, Some(Fit { laid, now: shown.rect, bottom }), window, cx)
                }),
            };
            stage = stage.children(element.map(|element| placed(*shown, element)));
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
        let bottom = matches!(kept.content, Content::Session { .. });
        let body = self.closed_body(kept, window, cx);
        let body = Fit { laid: kept.laid, now, bottom }.body(body);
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

/// `element` at its rectangle of this frame.
fn placed(shown: Shown, element: AnyElement) -> impl IntoElement {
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
        .child(element)
}
