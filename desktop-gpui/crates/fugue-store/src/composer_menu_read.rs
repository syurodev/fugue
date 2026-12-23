//! The composer store's side of the caret menus (FUG-579): what the shown target lets them ask about, one read sent, and
//! its answer handed to the views. Continuation of `composer.rs`.

use fugue_hostlink::{ComposerCommand, ComposerUpdate, MenuRead};
use gpui::Context;

use crate::command_menu::MenuContext;
use crate::composer::{ComposerEvent, ComposerStore};
use crate::composer_model::Target;

impl ComposerStore {
    /// A ticket for one menu read, held by no other read of this process.
    pub fn menu_ticket() -> u64 {
        crate::requester::next_token()
    }

    /// What the caret menus may ask about for the shown target; `None` until it has been read.
    pub fn menu_context(&self) -> Option<MenuContext> {
        match self.state.target() {
            Target::None => None,
            Target::Session(id) => self.state.info().map(|i| MenuContext {
                session_id: Some(id.clone()),
                vendor: i.vendor,
                workspace_id: i.workspace_id.clone(),
                root_name: i.root_name.clone(),
            }),
            Target::Draft(workspace_id) => self.state.draft().map(|d| MenuContext {
                session_id: None,
                vendor: d.choice.vendor,
                workspace_id: workspace_id.clone(),
                root_name: d.folder_name.clone(),
            }),
        }
    }

    /// Sends one menu read; the answer comes back as `ComposerEvent::Menu` under its ticket.
    pub fn read_menu(&mut self, ticket: u64, read: MenuRead, cx: &mut Context<Self>) {
        let session_id = self.menu_context().and_then(|c| c.session_id);
        self.send(ComposerCommand::Menu { ticket, session_id, requester: 0, read }, cx);
    }

    /// Takes a menu's answer and returns any other update. A menu's answer changes no composer state, so nothing else is
    /// redrawn.
    pub(crate) fn take_menu_answer(update: ComposerUpdate, cx: &mut Context<Self>) -> Option<ComposerUpdate> {
        let ComposerUpdate::Menu { ticket, result, .. } = update else { return Some(update) };
        cx.emit(ComposerEvent::Menu { ticket, answer: result.map(|a| *a).map_err(drop) });
        None
    }
}
