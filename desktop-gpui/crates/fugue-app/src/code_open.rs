//! A file pressed in a transcript (FUG-496): where it is read from, and which slot shows it.

use fugue_module_session::FileTarget;
use fugue_store::{CodeTab, SlotId, SlotKind};
use gpui::Context;
use gpui_component::notification::Notification;
use gpui_component::WindowExt as _;

use crate::frame::AppFrame;

const NO_ROOM: &str = "No slot is free to show the file: close one first";

impl AppFrame {
    /// The Code slot opens or comes into focus beside the session, on the session's workspace, with the file in view.
    /// A relative path is read below the root the session works in. The host reads it then, so it says what is there now.
    pub(crate) fn open_file(&mut self, session: &str, file: &FileTarget, cx: &mut Context<Self>) {
        if self.gated(cx) {
            return;
        }
        // What the host says of the open session; the sidebar, which a filter may narrow, only when it has not yet.
        let store = self.store.read(cx);
        let info = store.pane(session).and_then(|pane| pane.composer.read(cx).state().info()).filter(|info| !info.workspace_id.is_empty());
        let listed = || store.tree().find_session(session).map(|(workspace, _)| (workspace.id.clone(), String::new()));
        let Some((workspace, root)) = info.map(|info| (info.workspace_id.clone(), info.root_name.clone())).or_else(listed) else {
            return;
        };
        // The line of the tab being left is kept before another takes its place.
        self.sync_code(cx);
        let FileTarget { path, line, line_end, anchor } = file.clone();
        // A session starts in its root and never moves: that is what its relative paths are relative to.
        let root = if path.starts_with(['/', '~']) { String::new() } else { root };
        let tab = CodeTab { root, path, line, line_end, session_id: Some(session.to_owned()), ..CodeTab::default() };
        let before = self.grid.code().clone();
        if !self.grid.code_mut().open(&workspace, tab) {
            return;
        }
        // A heading is found in the document as it is read, not in its source.
        if anchor.is_some() {
            self.grid.code_mut().set_source(false);
        }
        if self.show_code_beside(session, cx) {
            self.focus_request = true;
            self.grid_changed(cx);
            // After the slot has the tab: the name is for the file it then has in view.
            return self.code.update(cx, |code, cx| code.go_to(anchor, cx));
        }
        // No slot can show it: the tabs stay as they were.
        *self.grid.code_mut() = before;
        if let Some(window) = cx.active_window() {
            cx.defer(move |cx| drop(window.update(cx, |_, window, cx| window.push_notification(Notification::warning(NO_ROOM), cx))));
        }
    }

    /// Never in place of the slot pressed, of the draft's, nor of one with this session, a running turn or words not yet
    /// sent.
    fn show_code_beside(&mut self, session: &str, cx: &mut Context<Self>) -> bool {
        let clicked = self.grid.active();
        let own = match self.grid.session_in(clicked) == Some(session) {
            true => clicked,
            false => self.grid.slot_showing(session).unwrap_or(clicked),
        };
        let taken: Vec<SlotId> = self
            .grid
            .slots()
            .iter()
            .filter(|slot| {
                let held = (slot.kind == SlotKind::Session).then(|| self.grid.session_in(slot.id)).flatten();
                slot.id == clicked || self.draft_slot == Some(slot.id) || held.is_some_and(|held| held == session || self.busy(held, cx))
            })
            .map(|slot| slot.id)
            .collect();
        self.grid.open_for_file(own, |id| taken.contains(&id)).is_some()
    }

    fn busy(&self, session: &str, cx: &Context<Self>) -> bool {
        let running = self.store.read(cx).pane(session).is_some_and(|pane| pane.composer.read(cx).state().working());
        running || self.session_views.get(session).is_some_and(|views| !views.composer.read(cx).text(cx).trim().is_empty())
    }
}
