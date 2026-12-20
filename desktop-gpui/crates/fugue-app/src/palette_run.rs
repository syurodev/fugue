//! The frame's side of the palette (FUG-431): the facts the predicates read, opening the overlay, and what a picked
//! row does. Every effect is an existing frame handler; each re-checks the vault gate and the facts at the moment of
//! the pick, so a row that went stale while the overlay was open does nothing.

use gpui::{Context, Window};

use crate::frame::AppFrame;
use crate::palette_commands::{runnable, Facts};
use crate::palette_list::{Mode, Pick};
use crate::slot::SlotCaps;

impl AppFrame {
    /// What the command predicates need, read from the frame as it is now.
    pub(crate) fn palette_facts(&self, cx: &gpui::App) -> Facts {
        let active = self.grid.active();
        let caps = SlotCaps::of(&self.grid, active);
        let store = self.store.read(cx);
        Facts {
            gated: self.gated(cx),
            live: store.is_live(),
            sidebar_open: self.sidebar_open,
            can_new_session: store.can_open_draft(),
            can_split_right: caps.split_right,
            can_close: caps.close,
            can_maximize: caps.maximize,
            maximized: caps.maximized,
        }
    }

    /// True while a text input the frame owns (the sidebar filter, a composer) has an IME composition: a chord then
    /// belongs to the input method, not to the palette.
    fn composing(&self, cx: &gpui::App) -> bool {
        self.filter.read(cx).is_composing()
            || self.draft_composer.read(cx).is_composing(cx)
            || self.session_views.values().any(|views| views.composer.read(cx).is_composing(cx))
    }

    pub(crate) fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.composing(cx) {
            return;
        }
        crate::palette::open(cx.weak_entity(), mode, window, cx);
    }

    /// Acts on a picked row. `beside` is Cmd/Ctrl+Enter and only means something for a session.
    pub(crate) fn run_palette_pick(&mut self, pick: &Pick, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        match pick {
            Pick::Command(id) => {
                let facts = self.palette_facts(cx);
                if let Some(spec) = runnable(id, &facts) {
                    (spec.run)(self, cx);
                }
            }
            Pick::Session(id) => {
                // The sidebar's own rule (`session_row_opened`): a plain pick focuses, replaces or opens as
                // `GridModel::place_session` says; beside is Cmd/Ctrl+click's.
                self.session_row_opened(id, beside, cx);
            }
            Pick::Workspace(id) => {
                if self.gated(cx) {
                    return;
                }
                self.sidebar_open = true;
                self.store.update(cx, |store, cx| store.reveal_workspace(id, cx));
                self.tree.update(cx, |tree, cx| tree.reveal_cursor(cx));
                let handle = self.tree.read(cx).focus_handle().clone();
                handle.focus(window, cx);
                cx.notify();
            }
        }
    }
}
