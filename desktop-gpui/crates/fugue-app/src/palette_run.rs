//! The frame's side of the palette (FUG-431): the facts the predicates read, opening the overlay, and what a picked
//! row does. Every effect is an existing frame handler; each re-checks the vault gate and the facts at the moment of
//! the pick, so a row that went stale while the overlay was open does nothing.

use gpui::{Context, Window};

use crate::frame::AppFrame;
use crate::modules::Section;
use crate::palette_commands::Facts;
use crate::palette_decide::{allowed, opening, Allowed, Opening};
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
            // `new_session` focuses a draft that is already open before it asks the store, so the predicate does too.
            can_new_session: self.draft_slot.is_some_and(|slot| self.grid.slot(slot).is_some())
                || self.window_state.read(cx).can_open_draft(cx),
            can_split_right: caps.split_right,
            can_close: caps.close,
            can_maximize: caps.maximize,
            maximized: caps.maximized,
        }
    }

    /// True while a text input the main window hosts has an IME composition: a chord then belongs to the input method,
    /// not to the palette (opening the overlay would take the focus and drop the marked text). That is the sidebar
    /// filter, the composers, the Inbox answer fields, the Vault form and gate fields and the Accounts code fields.
    /// The Settings window is a window of its own and never opens the palette.
    fn composing(&self, cx: &gpui::App) -> bool {
        self.filter.read(cx).is_composing()
            || self.draft_composer.read(cx).is_composing(cx)
            || self.session_views.values().any(|views| views.composer.read(cx).is_composing(cx))
            || self.inbox.read(cx).is_composing(cx)
            || self.vault_slot.read(cx).is_composing(cx)
            || self.vault_gate.read(cx).is_composing(cx)
            || self.accounts.read(cx).is_composing(cx)
            || self.database.read(cx).is_composing(cx)
            || self.database_tree.read(cx).is_composing(cx)
    }

    pub(crate) fn open_palette(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        let facts = self.palette_facts(cx);
        if let Opening::Open(mode) = opening(mode, &facts, self.composing(cx)) {
            crate::palette::open(cx.weak_entity(), mode, window, cx);
        }
    }

    /// Acts on a picked row. `beside` is Cmd/Ctrl+Enter and only means something for a session. What a row may do is
    /// decided from the facts now (`palette_decide::allowed`), not from those it was listed with.
    pub(crate) fn run_palette_pick(&mut self, pick: &Pick, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let facts = self.palette_facts(cx);
        match (allowed(pick, &facts), pick) {
            (Allowed::Command(spec), _) => (spec.run)(self, cx),
            (Allowed::Session, Pick::Session(id)) => {
                // The sidebar's own rule (`session_row_opened`): a plain pick focuses, replaces or opens as
                // `GridModel::place_session` says; beside is Cmd/Ctrl+click's. The keyboard follows into the slot.
                if self.session_row_opened(id, beside, cx) {
                    self.focus_request = true;
                }
            }
            (Allowed::Workspace, Pick::Workspace(id)) => self.reveal_workspace(id, window, cx),
            _ => {}
        }
    }

    /// Unfolds the workspace in the sidebar, puts the keyboard cursor on its row, scrolls to it and focuses the tree.
    fn reveal_workspace(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = true;
        self.set_section(Section::Sessions, cx);
        self.sync_modules(cx);
        self.store.update(cx, |store, cx| store.reveal_workspace(id, cx));
        self.tree.update(cx, |tree, cx| tree.reveal_cursor(cx));
        let handle = self.tree.read(cx).focus_handle().clone();
        handle.focus(window, cx);
        cx.notify();
    }
}
