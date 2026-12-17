//! Glue between the hostlink thread and the frame: updates from the link become view state, and the
//! user's choices (select a session, retry) become link commands. All of it is read-only.

use gpui::{Context, SharedString, Task};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::age::now_secs;
use crate::hostlink::{Command, LinkState, Update};
use crate::session_list::from_host;
use crate::AppFrame;

impl AppFrame {
    /// Applies the link's updates on the UI thread, for as long as the link lives.
    pub(crate) fn watch(mut updates: UnboundedReceiver<Update>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                if this.update(cx, |frame, cx| frame.apply(update, cx)).is_err() {
                    return;
                }
            }
        })
    }

    fn apply(&mut self, update: Update, cx: &mut Context<Self>) {
        match update {
            Update::Link(state) => {
                if matches!(state, LinkState::NotRunning | LinkState::Untrusted(_) | LinkState::VersionMismatch { .. }) {
                    self.groups.clear();
                }
                self.link = state;
            }
            Update::Sessions { sessions, workspaces } => {
                self.groups = from_host(&sessions, &workspaces, now_secs());
                if self.selected_session.is_none() {
                    // The layout is not saved yet, so the app opens on the first session of the first workspace.
                    let first = self.groups.iter().flat_map(|g| g.open.iter().chain(g.closed.iter())).next().map(|s| s.id.clone());
                    if let Some(id) = first {
                        self.select_session(id, cx);
                    }
                }
            }
            Update::Page { session_id, before_sequence, entries, has_more, took } => {
                self.transcript.update(cx, |t, cx| t.apply_page(&session_id, before_sequence, entries, has_more, took, cx));
            }
            Update::PageFailed { session_id } => self.transcript.update(cx, |t, cx| t.page_failed(&session_id, cx)),
            Update::Live { session_id, live } => self.transcript.update(cx, |t, cx| t.apply_live(&session_id, live, cx)),
        }
        cx.notify();
    }

    pub(crate) fn select_session(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.selected_session = Some(id.clone());
        if self.host.is_some() {
            self.transcript.update(cx, |t, cx| t.select(Some(id.to_string()), cx));
        }
        cx.notify();
    }

    pub(crate) fn toggle_fold(&mut self, group: &SharedString, cx: &mut Context<Self>) {
        if !self.fold_open.remove(group) {
            self.fold_open.insert(group.clone());
        }
        cx.notify();
    }

    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = &self.host {
            host.send(Command::Retry);
            self.link = LinkState::Connecting;
            cx.notify();
        }
    }
}
