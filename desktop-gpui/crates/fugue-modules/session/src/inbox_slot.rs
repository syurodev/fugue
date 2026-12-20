//! The Inbox slot (FUG-418): every pending request, in the host's order. A confirm or select request is the same card as in the
//! transcript (`approval_card::card`); a question is answered here (`inbox_question`, `inbox_secret`); a team proposal is listed
//! read-only. The list is the approvals model's (`ApprovalsStore`: one re-read on the `interaction` topic, no poller of its own).
//!
//! Rules of the host are applied as data (the store's draft), nothing is worded or decided here. No shortcut answers a request:
//! only a click on a button does, and Enter in a field sends nothing. A typed secret is emptied after sending, on a failure and
//! when the vault locks.

use std::collections::HashMap;

use fugue_store::{ltr, ApprovalEntry, ApprovalsStore, CardKind, SessionStore, VaultStore};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, App, Context, Entity, IntoElement, Render, SharedString, Window};
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{scroll_y, EmptyState, Tokens, COLUMN, GUTTER, SCROLL_MAX_TEXT, TEXT_BODY, TEXT_SM};

use crate::approval_card;
use crate::inbox_inputs::CardInputs;

pub struct InboxSlotView {
    pub(crate) approvals: Entity<ApprovalsStore>,
    pub(crate) vault: Entity<VaultStore>,
    sessions: Entity<SessionStore>,
    /// The request the Inbox was opened on: it is listed first.
    focus: Option<String>,
    pub(crate) inputs: HashMap<String, CardInputs>,
}

impl InboxSlotView {
    pub fn new(sessions: Entity<SessionStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (approvals, vault) = {
            let store = sessions.read(cx);
            (store.approvals().clone(), store.vault().clone())
        };
        // The clean-up of a request that went (its typed secret emptied, its fields dropped) runs on every change of the model,
        // not on a draw: the Inbox may not be the module in view.
        cx.observe_in(&approvals, window, |this, _, window, cx| {
            this.sync_inputs(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe(&sessions, |_, _, cx| cx.notify()).detach();
        // The vault locking drops every typed value, pick and save request: the list they came from is unreadable.
        cx.observe_in(&vault, window, |this, vault, window, cx| {
            if !vault.read(cx).state().can_mutate_secrets() {
                for inputs in this.inputs.values() {
                    inputs.clear_secrets(window, cx);
                }
                this.approvals.update(cx, |a, cx| a.vault_locked(cx));
            }
            cx.notify();
        })
        .detach();
        Self { approvals, vault, sessions, focus: None, inputs: HashMap::new() }
    }

    /// True while the input method holds an uncommitted composition in an answer field of any card.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.inputs.values().any(|card| card.is_composing(cx))
    }

    /// The slot was opened: the saved secrets are read again, so a picker lists what the vault holds now.
    pub fn opened(&mut self, focus: Option<String>, cx: &mut Context<Self>) {
        self.focus = focus;
        self.vault.update(cx, |vault, cx| vault.refresh_secrets(cx));
        cx.notify();
    }

    /// "Workspace / session title" of a request, drawn left to right; `None` when the session is not in the tree.
    fn session_label(&self, session_id: &str, cx: &gpui::App) -> Option<SharedString> {
        let store = self.sessions.read(cx);
        let (workspace, row) = store.tree().find_session(session_id)?;
        let label = if workspace.name.is_empty() { row.title.clone() } else { format!("{} / {}", workspace.name, row.title) };
        Some(SharedString::from(ltr(&label)))
    }

    fn card_of(&self, entry: &ApprovalEntry, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let body = match entry.request.card.kind {
            CardKind::Question => self.question_card(entry, cx),
            CardKind::TeamProposal | CardKind::Unknown => self.proposal_card(entry, cx),
            CardKind::Confirm | CardKind::Select => approval_card::card(entry, &self.approvals, None, cx),
        };
        let focused = self.focus.as_deref() == Some(entry.request.request_id.as_str());
        let crumb = self
            .session_label(&entry.request.session_id, cx)
            .map(|label| div().px_1().text_size(px(TEXT_SM)).text_color(if focused { t.fg } else { t.fg_muted }).child(label));
        v_flex().w_full().min_w_0().gap_1().children(crumb).child(body).into_any_element()
    }

    /// A team proposal is listed, not answered: the host offers no form or action for it.
    fn proposal_card(&self, entry: &ApprovalEntry, cx: &Context<Self>) -> AnyElement {
        let t = Tokens::of(cx);
        let card = &entry.request.card;
        let mut body = ui_kit::panel_card(cx).child(approval_card::heading_line(entry, Lucide::Users, cx));
        if !card.prompt.is_empty() {
            body = body.child(div().text_size(px(TEXT_BODY)).text_color(t.fg).child(SharedString::from(card.prompt.clone())));
        }
        if !card.body.is_empty() {
            let text = div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(card.body.clone()));
            body = body.child(scroll_y(format!("inbox-proposal-{}", entry.request.request_id), px(SCROLL_MAX_TEXT)).child(text));
        }
        body.child(div().text_size(px(TEXT_SM)).text_color(t.fg_muted).child(SharedString::from(card.team_proposal_note.clone())))
            .into_any_element()
    }
}

impl Render for InboxSlotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_inputs(window, cx);
        let mut entries: Vec<&ApprovalEntry> = self.approvals.read(cx).state().all().collect();
        if entries.is_empty() {
            // The shared empty state wraps its text inside the slot, so a narrow column does not clip it.
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    EmptyState::new(Lucide::Inbox, "No pending approvals")
                        .description("Approval requests and agent questions from sessions will appear here."),
                )
                .into_any_element();
        }
        // The request the Inbox was opened on comes first; every other keeps the host's order.
        if let Some(focus) = &self.focus {
            entries.sort_by_key(|e| e.request.request_id != *focus);
        }
        let cards: Vec<_> = entries.into_iter().map(|e| self.card_of(e, cx)).collect();
        let column = div().w_full().max_w(px(COLUMN)).flex().flex_col().gap_3().children(cards);
        scroll_y("inbox-list", window.viewport_size().height)
            .size_full()
            .px(px(GUTTER))
            .py_4()
            .flex()
            .justify_center()
            .child(column)
            .into_any_element()
    }
}
