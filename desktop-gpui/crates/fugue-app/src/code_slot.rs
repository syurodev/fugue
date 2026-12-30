//! The window's Code slot and its grid: the grid owns the tabs, so that they are saved with the layout, and the slot
//! is told of each change (FUG-496).

use fugue_module_code::{tab_key, CloseTab, CodeAction, CodeSlot, NextTab, PreviousTab, KEY_CONTEXT};
use fugue_module_session::FileTarget;
use fugue_store::{CodeState, CodeTab, Renamed, SessionStore, SlotKind};
use gpui::prelude::*;
use gpui::{Context, Div, Entity, SharedString, Stateful, Window};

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
        let code = self.grid.code();
        if let Some(((workspace, root, path), line)) = self.code.read(cx).position(code.jumps(), cx) {
            // The same path in another workspace is another file.
            let held =
                code.shown() == Some(workspace.as_str()) && code.active().is_some_and(|(_, tab)| tab.root == root && tab.path == path);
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

    /// A file named in the transcript of `session` was pressed: the Code slot opens or comes into focus, on the
    /// session's workspace, with that file in view. The host reads it then, so it says what is there now.
    pub(crate) fn open_file(&mut self, session: &str, file: &FileTarget, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        let Some(workspace) = self.store.read(cx).tree().find_session(session).map(|(ws, _)| ws.id.clone()) else {
            return;
        };
        // The line of the tab being left is kept before another takes its place.
        self.sync_code(cx);
        let FileTarget { path, line, line_end } = file.clone();
        let tab = CodeTab { path, line, line_end, session_id: Some(session.to_owned()), ..CodeTab::default() };
        if !self.grid.code_mut().open(&workspace, tab) {
            return;
        }
        self.grid.open_beside_active(SlotKind::Code);
        self.focus_request = true;
        self.grid_changed(cx);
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
        let at = |code: &CodeState, key: &SharedString| code.tabs().position(|tab| tab_key(tab) == key.as_ref());
        match action {
            CodeAction::Activate(key) => {
                if let Some(at) = at(code, key) {
                    code.activate(at);
                }
            }
            CodeAction::Close(key) => {
                if let Some(at) = at(code, key) {
                    code.close(at);
                }
            }
            CodeAction::CloseOthers(key) => {
                let others: Vec<String> = code.tabs().map(tab_key).filter(|held| held != key.as_ref()).collect();
                for other in others {
                    if let Some(at) = at(code, &other.into()) {
                        code.close(at);
                    }
                }
                if let Some(at) = at(code, key) {
                    code.activate(at);
                }
            }
            CodeAction::Move { key, to } => {
                if let Some(from) = at(code, key) {
                    code.move_tab(from, *to);
                }
            }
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

    /// Gives the slot `wrapper`, which shows the module with a file open, the keys of its tabs. On the slot and not on
    /// its body, so that they are heard from its header too.
    pub(crate) fn code_keys(&self, wrapper: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.grid.code().active().is_none() {
            return wrapper;
        }
        wrapper
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                if let Some((_, tab)) = this.grid.code().active() {
                    this.code_asked(&CodeAction::Close(tab_key(tab).into()), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| this.step_tab(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousTab, _, cx| this.step_tab(-1, cx)))
    }

    fn step_tab(&mut self, by: isize, cx: &mut Context<Self>) {
        let code = self.grid.code();
        let (Some((at, _)), count) = (code.active(), code.tabs().count()) else { return };
        let next = (at as isize + by).rem_euclid(count as isize) as usize;
        let key = code.tabs().nth(next).map(tab_key);
        if let Some(key) = key {
            self.code_asked(&CodeAction::Activate(key.into()), cx);
        }
    }
}

#[cfg(test)]
#[path = "code_slot_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "file_click_tests.rs"]
mod click_tests;
