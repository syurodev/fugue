//! The views of the shown sessions (FUG-435): one transcript view and one composer view per session pane the store
//! holds, built when the pane appears and dropped with it, plus the one composer view of the new-session draft. The
//! store owns the panes; this is only what draws them.

use std::sync::Arc;

use fugue_module_session::{Composer, OpenFile, SubagentCard, SubagentsSlotView, TeamCard, TranscriptEvent, TranscriptView};
use gpui::prelude::*;
use gpui::{App, Context, Entity, EntityId, Subscription, Window};

use crate::frame::AppFrame;

/// What draws one session pane.
pub(crate) struct SessionViews {
    /// The transcript entity of the pane these views draw: a pane made again for the same session is another one.
    pane: EntityId,
    pub(crate) transcript: Entity<TranscriptView>,
    pub(crate) composer: Entity<Composer>,
    pub(crate) subagents: Entity<SubagentsSlotView>,
    _inbox: Subscription,
}

impl AppFrame {
    /// Builds the views of the panes this window shows that appeared and drops those of panes that are gone or that this window no
    /// longer shows. A pane is the store's, one per session however many windows show it, so each window draws its own views of
    /// it. The text typed in a dropped composer is kept in the store only when its pane went with it; while another window
    /// still shows the pane, the text is that window's too.
    pub(crate) fn sync_session_views(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let mine = self.grid.shown_sessions();
        let seen = (store.read(cx).pane_epoch(), mine.clone());
        if self.panes_seen.as_ref() == Some(&seen) {
            return;
        }
        self.panes_seen = Some(seen);
        let replaced = |id: &String, views: &SessionViews, cx: &App| {
            store.read(cx).pane(id).map(|pane| pane.transcript.entity_id()) != Some(views.pane)
        };
        let gone: Vec<String> = self
            .session_views
            .iter()
            .filter(|(id, views)| replaced(id, views, cx) || !mine.contains(id))
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            if let Some(views) = self.session_views.remove(&id) {
                if replaced(&id, &views, cx) {
                    let text = views.composer.read(cx).text(cx);
                    store.update(cx, |store, _| store.keep_session_text(&id, text));
                }
            }
        }
        let ids: Vec<String> = mine.into_iter().filter(|id| store.read(cx).pane(id).is_some()).collect();
        let approvals = store.read(cx).approvals().clone();
        for id in ids {
            if self.session_views.contains_key(&id) {
                continue;
            }
            let Some(pane) = store.read(cx).pane(&id).cloned() else { continue };
            let transcript = cx.new(|cx| TranscriptView::new(pane.transcript.clone(), approvals.clone(), cx));
            let (session, subagents_store) = (id.clone(), pane.subagents.clone());
            let inbox = cx.subscribe(&transcript, move |this, _, event: &TranscriptEvent, cx| match event {
                TranscriptEvent::OpenInbox(request_id) => this.open_inbox(Some(request_id.clone()), cx),
                TranscriptEvent::OpenFile(file) => this.open_file(&session, file, cx),
                TranscriptEvent::OpenSubagents(run) => {
                    this.open_subagents(session.clone(), cx);
                    subagents_store.update(cx, |store, cx| match run {
                        Some(run) => store.open_run(run.clone(), cx),
                        None => store.back_to_list(cx),
                    });
                }
            });
            let pane_id = pane.transcript.entity_id();
            let composer = cx.new(|cx| Composer::new(pane.composer.clone(), Some(pane.transcript.clone()), window, cx));
            let frame_weak = cx.entity().downgrade();
            let file_frame = frame_weak.clone();
            let session = id.clone();
            let open_file: OpenFile = Arc::new(move |file, cx| {
                file_frame.update(cx, |this, cx| this.open_file(&session, &file, cx)).ok();
            });
            let subagents = cx.new(|cx| {
                SubagentsSlotView::new(
                    pane.subagents.clone(),
                    pane.transcript.clone(),
                    approvals.clone(),
                    move |request_id, cx| {
                        frame_weak.update(cx, |this, cx| this.open_inbox(Some(request_id), cx)).ok();
                    },
                    open_file,
                    cx,
                )
            });
            // Where the keyboard goes if a pill of the composer's row leaves while its card has it.
            let field = composer.read(cx).input_focus(cx);
            let fallback = field.clone();
            let frame_weak = cx.entity().downgrade();
            let team_card = cx.new(|cx| {
                let open = move |session: &str, cx: &mut App| {
                    frame_weak
                        .update(cx, |this, cx| {
                            this.focus_request = true;
                            this.session_row_opened(session, false, cx);
                        })
                        .ok();
                };
                TeamCard::pill(store.clone(), id.clone(), open, fallback, window, cx)
            });
            let (sessions, session_id) = (store.clone(), id.clone());
            let frame_weak = cx.entity().downgrade();
            let subagent_card = cx.new(|cx| {
                let opened = session_id.clone();
                let open_slot = move |cx: &mut App| {
                    frame_weak.update(cx, |this, cx| this.open_subagents(opened.clone(), cx)).ok();
                };
                SubagentCard::new(pane.subagents.clone(), sessions, session_id, open_slot, field, window, cx)
            });
            composer.update(cx, |composer, cx| composer.set_pills(subagent_card, team_card, cx));
            let accounts = store.read(cx).accounts().clone();
            composer.update(cx, |composer, cx| composer.set_accounts(accounts, cx));
            if let Some((_, arrival)) = self.arrival.take_if(|(started, _)| *started == id) {
                composer.update(cx, |composer, cx| composer.arrive(arrival, crate::slot_content::DRAFT_TITLE, cx));
            }
            let views = SessionViews { pane: pane_id, transcript, composer, subagents, _inbox: inbox };
            self.session_views.insert(id, views);
        }
    }
}
