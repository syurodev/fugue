//! The Inbox slot (FUG-418): every pending request, in the host's order. A confirm or select request is the same card as in the
//! transcript (`approval_card::card`); a question is answered here (`inbox_question`, `inbox_secret`); a team proposal is listed
//! read-only. The list is the approvals model's (`ApprovalsStore`: one re-read on the `interaction` topic, no poller of its own).
//!
//! Rules of the host are applied as data (the store's draft), nothing is worded or decided here. No shortcut answers a request:
//! only a click on a button does, and Enter in a field sends nothing. A typed secret is emptied after sending, on a failure and
//! when the vault locks.

use std::collections::HashMap;
use std::time::Duration;

use fugue_store::{ltr, ApprovalEntry, ApprovalsStore, Arrivals, CardKind, SessionStore, VaultStore, ENTER_MS};
use gpui::prelude::*;
use gpui::{div, AnyElement, App, Context, Entity, IntoElement, Render, SharedString, Window};
use gpui_component::v_flex;
use gpui_kit_assets::IconName as Lucide;
use ui_kit::{
    appear, button, scroll_y, waiting, ButtonKind, ControlSize, EmptyState, Tokens, COLUMN, GUTTER, SCROLL_MAX_TEXT, TEXT_BODY, TEXT_SM,
};

use crate::approval_card;
use crate::inbox_inputs::CardInputs;
use ui_kit::{centered_scroll, px};

pub struct InboxSlotView {
    pub(crate) approvals: Entity<ApprovalsStore>,
    pub(crate) vault: Entity<VaultStore>,
    sessions: Entity<SessionStore>,
    /// The request the Inbox was opened on: it is listed first.
    focus: Option<String>,
    pub(crate) inputs: HashMap<String, CardInputs>,
    /// Which requests arrived while the list was on screen, and so fade in (FUG-574).
    arrivals: Arrivals,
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
            this.note_arrivals(cx);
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
        let mut this = Self { approvals, vault, sessions, focus: None, inputs: HashMap::new(), arrivals: Arrivals::default() };
        this.note_arrivals(cx);
        this
    }

    fn note_arrivals(&mut self, cx: &App) {
        let state = self.approvals.read(cx).state();
        if state.loaded() {
            let ids: Vec<&str> = state.all().map(|e| e.request.request_id.as_str()).collect();
            self.arrivals.observe(&ids, &[]);
        }
    }

    /// True while the input method holds an uncommitted composition in an answer field of any card.
    pub fn is_composing(&self, cx: &App) -> bool {
        self.inputs.values().any(|card| card.is_composing(cx))
    }

    /// The slot was opened: the saved secrets are read again, so a picker lists what the vault holds now.
    pub fn opened(&mut self, focus: Option<String>, cx: &mut Context<Self>) {
        self.focus = focus;
        // What the list holds as it comes on screen is not an arrival.
        self.arrivals.reset();
        self.note_arrivals(cx);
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
            CardKind::Confirm | CardKind::Select => approval_card::card(entry, &self.approvals, None, true, cx),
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
        let state = self.approvals.read(cx).state();
        if !state.loaded() {
            if !state.failed() {
                return waiting("inbox-wait", "Loading approvals\u{2026}", cx).into_any_element();
            }
            let approvals = self.approvals.clone();
            let retry = button("inbox-retry", "Retry", ButtonKind::Secondary, ControlSize::Compact)
                .on_click(move |_, _, cx| approvals.update(cx, |a, cx| a.retry(cx)));
            let failed = EmptyState::new(Lucide::TriangleAlert, "Could not load the approvals").action(retry);
            return centered_scroll("inbox-failed", failed);
        }
        if entries.is_empty() {
            // The shared empty state wraps its text inside the slot, so a narrow column does not clip it.
            let empty = EmptyState::new(Lucide::Inbox, "No pending approvals")
                .description("Approval requests and agent questions from sessions will appear here.");
            return centered_scroll("inbox-empty", empty);
        }
        // The request the Inbox was opened on comes first; every other keeps the host's order.
        if let Some(focus) = &self.focus {
            entries.sort_by_key(|e| e.request.request_id != *focus);
        }
        let still = ui_kit::motion_off(window, cx);
        if still {
            self.arrivals.hush();
        }
        let cards: Vec<_> = entries
            .into_iter()
            .map(|e| {
                let card = self.card_of(e, cx);
                // The wrapper is always there, so a card keeps its focus when its fade ends.
                let wrapper = div().w_full().child(card);
                match self.arrivals.fade(&e.request.request_id, still) {
                    Some(fade) => {
                        let [age, delay, rise] = [fade.age_ms, fade.delay_ms, ENTER_MS].map(Duration::from_millis);
                        appear(wrapper, age, delay, rise, window, cx)
                    }
                    None => wrapper,
                }
            })
            .collect();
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
