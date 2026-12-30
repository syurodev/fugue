//! The window's Code slot and its grid: the grid owns the tabs, so that they are saved with the layout, and the slot
//! is told of each change (FUG-496).

use fugue_module_code::{CodeAction, CodeSlot};
use fugue_store::{CodeTab, Renamed, SessionStore, SlotKind};
use gpui::prelude::*;
use gpui::{Context, Entity, Window};

use crate::frame::AppFrame;

/// The Code slot of the window `window_id`, heard by its frame.
pub(crate) fn create(window_id: &str, store: &Entity<SessionStore>, window: &mut Window, cx: &mut Context<AppFrame>) -> Entity<CodeSlot> {
    let code = cx.new(|cx| CodeSlot::new(window_id, store.clone(), cx));
    cx.subscribe(&code, |this, _, action: &CodeAction, cx| this.code_asked(action, cx)).detach();
    // A file may have changed while the window was away; unchanged, nothing is sent back.
    cx.observe_window_activation(window, |this, window, cx| {
        if window.is_window_active() {
            this.code.update(cx, |code, cx| code.reread(cx));
        }
    })
    .detach();
    cx.on_release(|this, cx| this.code.update(cx, |code, cx| code.close(cx))).detach();
    code
}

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
        let (locked, open) = (self.gated(cx), self.grid.is_open(SlotKind::Code));
        let code = self.grid.code();
        self.code.update(cx, |slot, cx| slot.sync(open, locked, code, cx));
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
        // A scroll changes nothing drawn elsewhere: it is only saved, at the store's own pace.
        if *action == CodeAction::Scrolled {
            return self.save_layout(cx);
        }
        let code = self.grid.code_mut();
        let session = code.active().and_then(|(_, tab)| tab.session_id.clone());
        match action {
            CodeAction::Activate(at) => code.activate(*at),
            CodeAction::Close(at) => code.close(*at),
            CodeAction::Move { from, to } => code.move_tab(*from, *to),
            CodeAction::Source(source) => code.set_source(*source),
            CodeAction::Workspace(workspace) => code.show(workspace),
            CodeAction::Renamed(Renamed { from, to, spelled }) => {
                code.name(&from.workspace_id, &from.root, &from.path, (&to.root, &to.path), *spelled)
            }
            CodeAction::Gone(workspace) => code.forget(workspace),
            CodeAction::Scrolled => {}
            CodeAction::Open { path, line, line_end } => {
                if let Some(workspace) = code.shown().map(str::to_owned) {
                    let (path, line, line_end) = (path.clone(), *line, *line_end);
                    code.open(&workspace, CodeTab { path, line, line_end, session_id: session, ..CodeTab::default() });
                }
            }
        };
        self.grid_changed(cx);
    }
}
