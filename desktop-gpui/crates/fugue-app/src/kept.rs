//! What a slot goes on drawing once the model has moved on: a closed slot while it folds away (`grid_motion.rs`) and
//! the old module while a slot changes to another (`module_switch.rs`). A picture: it takes no focus, its composer
//! stops listening, and a view that is drawn elsewhere by now is not drawn in it.

use fugue_module_session::{Composer, SubagentsSlotView, TranscriptView};
use fugue_store::{Slot, SlotKind};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, FocusHandle, SharedString, Window};
use gpui_kit_assets::IconName as Lucide;

use crate::frame::{AppFrame, SlotFocus};
use crate::grid_geometry::Rect;
use crate::module_switch::Shows;
use crate::slot::SlotCaps;

/// What a closed slot draws while it folds away, and a slot that changes module while the old one fades, taken before
/// the change.
pub(crate) struct Kept {
    pub(crate) slot: Slot,
    pub(crate) icon: Lucide,
    pub(crate) title: SharedString,
    pub(crate) subtitle: SharedString,
    pub(crate) caps: SlotCaps,
    pub(crate) content: Content,
    /// The rectangle its body was laid out at, which it keeps.
    pub(crate) laid: Rect,
    /// Set once it is closed: focus that finds its way into it is dropped.
    pub(crate) deaf: Option<SlotFocus>,
}

impl Kept {
    pub(crate) fn kind(&self) -> SlotKind {
        self.slot.kind
    }

    pub(crate) fn shows(&self) -> Shows {
        let session = match &self.content {
            Content::Session { id, .. } => Some(id.clone()),
            _ => None,
        };
        Shows { kind: self.slot.kind, session, draft: matches!(self.content, Content::Draft { .. }) }
    }

    pub(crate) fn header_names(&self) -> (Lucide, SharedString, SharedString) {
        (self.icon, self.title.clone(), self.subtitle.clone())
    }

    pub(crate) fn deaf_handle(&self) -> Option<&FocusHandle> {
        self.deaf.as_ref().map(|deaf| &deaf.handle)
    }
}

pub(crate) enum Content {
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

impl AppFrame {
    /// What `slot` draws now, taken before a change that takes it away.
    pub(crate) fn keep(&self, slot: Slot, laid: Rect, cx: &App) -> Kept {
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

    /// Makes what was kept of a slot a picture: the keyboard cannot get into it and its composer stops listening.
    pub(crate) fn deafen(&mut self, kept: &mut Kept, window: &mut Window, cx: &mut Context<Self>) {
        if kept.deaf.is_some() {
            return;
        }
        let handle = cx.focus_handle();
        let _subscription = cx.on_focus_in(&handle, window, |_, window, cx| window.blur(cx));
        kept.deaf = Some(SlotFocus { handle, _subscription });
        if let Content::Session { id: session, composer, .. } = &kept.content {
            if !self.grid.shown_sessions().contains(session) {
                composer.update(cx, |composer, cx| composer.retire(cx));
            }
        }
    }

    /// Whether another slot draws what was kept by now: a view is never drawn twice.
    pub(crate) fn drawn_elsewhere(&self, kept: &Kept) -> bool {
        match &kept.content {
            Content::Session { id, .. } => self.grid.slot_showing(id).is_some(),
            Content::Draft { .. } => self.draft_slot.is_some(),
            _ => !kept.slot.kind.can_repeat() && self.grid.is_open(kept.slot.kind),
        }
    }

    /// What a closed slot held. Nothing when another slot draws it by now.
    pub(crate) fn closed_body(&mut self, kept: &Kept, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.drawn_elsewhere(kept) {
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
