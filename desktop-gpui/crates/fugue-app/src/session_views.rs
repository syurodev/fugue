//! The views of the shown sessions (FUG-435): one transcript view and one composer view per session pane the store
//! holds, built when the pane appears and dropped with it, plus the one composer view of the new-session draft. The
//! store owns the panes; this is only what draws them.

use fugue_module_session::{Composer, TranscriptEvent, TranscriptView};
use gpui::prelude::*;
use gpui::{App, Context, Entity, EntityId, Subscription, Window};

use crate::frame::AppFrame;

/// What draws one session pane.
pub(crate) struct SessionViews {
    /// The transcript entity of the pane these views draw: a pane made again for the same session is another one.
    pane: EntityId,
    pub(crate) transcript: Entity<TranscriptView>,
    pub(crate) composer: Entity<Composer>,
    _inbox: Subscription,
}

impl AppFrame {
    /// Builds the views of panes that appeared and drops those of panes that are gone, keeping the text typed in a
    /// dropped composer in the store, so it is there when the session is shown again.
    pub(crate) fn sync_session_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let epoch = store.read(cx).pane_epoch();
        if self.panes_seen == Some(epoch) {
            return;
        }
        self.panes_seen = Some(epoch);
        let ids = store.read(cx).pane_ids();
        let stale = |id: &String, views: &SessionViews, cx: &App| {
            store.read(cx).pane(id).map(|pane| pane.transcript.entity_id()) != Some(views.pane)
        };
        let gone: Vec<String> = self.session_views.iter().filter(|(id, views)| stale(id, views, cx)).map(|(id, _)| id.clone()).collect();
        for id in gone {
            if let Some(views) = self.session_views.remove(&id) {
                let text = views.composer.read(cx).text(cx);
                store.update(cx, |store, _| store.keep_session_text(&id, text));
            }
        }
        let approvals = store.read(cx).approvals().clone();
        for id in ids {
            if self.session_views.contains_key(&id) {
                continue;
            }
            let Some(pane) = store.read(cx).pane(&id).cloned() else { continue };
            let transcript = cx.new(|cx| TranscriptView::new(pane.transcript.clone(), approvals.clone(), cx));
            let inbox = cx.subscribe(&transcript, |this, _, event: &TranscriptEvent, cx| {
                let TranscriptEvent::OpenInbox(request_id) = event;
                this.open_inbox(Some(request_id.clone()), cx);
            });
            let pane_id = pane.transcript.entity_id();
            let composer = cx.new(|cx| Composer::new(pane.composer.clone(), Some(pane.transcript), window, cx));
            self.session_views.insert(id, SessionViews { pane: pane_id, transcript, composer, _inbox: inbox });
        }
    }

    /// The views of the session the Session slot shows: the sidebar's selection.
    pub(crate) fn selected_session_views(&self, cx: &App) -> Option<&SessionViews> {
        self.session_views.get(self.store.read(cx).selected()?)
    }

    /// The composer view that takes the keyboard when the Session slot is focused: the draft's when one is open.
    pub(crate) fn session_composer(&self, cx: &App) -> Option<&Entity<Composer>> {
        if self.store.read(cx).draft().is_some() {
            return Some(&self.draft_composer);
        }
        self.selected_session_views(cx).map(|views| &views.composer)
    }
}
