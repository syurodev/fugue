//! The window's Code slot and its grid: the grid owns the tabs, so that they are saved with the layout, and the slot
//! is told of each change (FUG-496).

use fugue_module_code::CodeAction;
use fugue_store::SlotKind;
use gpui::Context;

use crate::frame::AppFrame;

impl AppFrame {
    /// Keeps the line the person is at with its tab, then hands the slot the tabs.
    pub(crate) fn sync_code(&mut self, cx: &mut Context<Self>) {
        if let Some(((root, path), line)) = self.code.read(cx).position(cx) {
            let held = self.grid.code().active().is_some_and(|(_, tab)| tab.root == root && tab.path == path);
            if held {
                self.grid.code_mut().set_scroll(line);
            }
        }
        // Behind the vault gate nothing is read.
        let open = !self.gated(cx) && self.grid.is_open(SlotKind::Code);
        let code = self.grid.code();
        self.code.update(cx, |slot, cx| slot.sync(open, code, cx));
    }

    /// Opened from the rail or the palette with no workspace yet: the active session's, else the first one.
    pub(crate) fn code_opened(&mut self, cx: &mut Context<Self>) {
        if self.grid.code().shown().is_none() {
            if let Some((workspace, _)) = self.vault_workspace(cx) {
                self.grid.code_mut().show(&workspace);
            }
        }
    }

    pub(crate) fn code_asked(&mut self, action: &CodeAction, cx: &mut Context<Self>) {
        // The line of the tab being left is kept before another takes its place.
        self.sync_code(cx);
        let code = self.grid.code_mut();
        match action {
            CodeAction::Activate(at) => code.activate(*at),
            CodeAction::Close(at) => code.close(*at),
            CodeAction::Move { from, to } => code.move_tab(*from, *to),
            CodeAction::Source(source) => code.set_source(*source),
            CodeAction::Workspace(workspace) => code.show(workspace),
        };
        self.grid_changed(cx);
    }
}
