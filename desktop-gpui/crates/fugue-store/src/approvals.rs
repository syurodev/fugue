//! The approvals store: a GPUI model over `ApprovalsState` that sends the user's clicks to the link as commands and folds the
//! answers back in (FUG-416). The transcript view observes it and never sees the hostlink. The rules are in
//! `approvals_model.rs`, the wording of a failure in `approvals_words.rs`.

use fugue_hostlink::{approvals_refused, ApprovalsCommand, ApprovalsUpdate, Command, Handle, SecretText};
use gpui::Context;

use crate::approvals_draft::Draft;
use crate::approvals_model::ApprovalsState;

pub struct ApprovalsStore {
    state: ApprovalsState,
    /// `None` in demo mode: nothing is sent.
    host: Option<Handle>,
    /// How many times the vault locked: a view that sees it move drops what it keeps of departed cards.
    locks: u64,
}

impl ApprovalsStore {
    pub fn new(host: Option<Handle>) -> Self {
        let mut state = ApprovalsState::default();
        state.set_loaded(host.is_none());
        Self { state, host, locks: 0 }
    }

    /// Reads the list again after a failed first read.
    /// One request waiting in this session, for a view test: the host's wire types are not a view crate's to build.
    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_pending(&mut self, session_id: &str, cx: &mut Context<Self>) {
        let request = fugue_hostlink::pb::interaction::PendingRequest {
            request_id: "seeded".into(),
            session_id: session_id.into(),
            card: Some(Default::default()),
            ..Default::default()
        };
        self.signal(cx);
        let result = Ok(Box::new(fugue_hostlink::Pending { requests: vec![request.into()] }));
        self.apply(ApprovalsUpdate::Pending { seq: 1, result }, cx);
    }

    pub fn retry(&mut self, cx: &mut Context<Self>) {
        let commands = self.state.retry();
        self.send_all(commands, cx);
        cx.notify();
    }

    /// The demo only: stands for a list the host has not answered yet.
    pub(crate) fn demo_loaded(&mut self, loaded: bool, cx: &mut Context<Self>) {
        self.state.set_loaded(loaded);
        cx.notify();
    }

    pub fn state(&self) -> &ApprovalsState {
        &self.state
    }

    fn fresh() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    fn send_all(&mut self, commands: Vec<ApprovalsCommand>, cx: &mut Context<Self>) {
        let Some(host) = self.host.clone() else { return };
        for command in commands {
            let refusal = approvals_refused(&command);
            // A command that cannot leave the app (the link thread is gone) is answered with a lost connection, so no card
            // stays off waiting for an answer.
            if !host.send(Command::Approvals(command)) {
                self.apply(refusal, cx);
            }
        }
    }

    /// A click on one of a card's buttons.
    pub fn answer(&mut self, request_id: &str, action_id: &str, cx: &mut Context<Self>) {
        self.state.tick(cx.background_executor().now());
        if let Some(command) = self.state.answer(request_id, action_id, &Self::fresh()) {
            self.send_all(vec![command], cx);
        }
        cx.notify();
    }

    /// The submit of a question request. Returns whether an answer was sent; the caller then empties its secret fields.
    /// `read_secret` reads the value typed for a question, once, and only for a question answered by a typed value.
    pub fn submit(
        &mut self,
        request_id: &str,
        listed: &dyn Fn(&str) -> bool,
        read_secret: impl FnMut(&str, &gpui::App) -> SecretText,
        cx: &mut Context<Self>,
    ) -> bool {
        self.state.tick(cx.background_executor().now());
        let mut read_secret = read_secret;
        let command = self.state.submit(request_id, &Self::fresh(), listed, |question| read_secret(question, cx));
        let sent = command.is_some();
        if let Some(command) = command {
            self.send_all(vec![command], cx);
        }
        cx.notify();
        sent
    }

    /// Changes what is chosen or typed for a question request.
    pub fn edit_draft(&mut self, request_id: &str, edit: impl FnOnce(&mut Draft), cx: &mut Context<Self>) {
        if let Some(draft) = self.state.draft_mut(request_id) {
            edit(draft);
            cx.notify();
        }
    }

    /// The vault locked: every draft drops its typed values, picks and save requests.
    pub fn vault_locked(&mut self, cx: &mut Context<Self>) {
        self.locks += 1;
        for id in self.state.all().map(|e| e.request.request_id.clone()).collect::<Vec<_>>() {
            if let Some(draft) = self.state.draft_mut(&id) {
                draft.on_vault_locked();
            }
        }
        cx.notify();
    }

    /// Changes each time the vault locks.
    pub fn locks(&self) -> u64 {
        self.locks
    }

    /// How many requests wait for the user.
    pub fn pending_count(&self) -> usize {
        self.state.len()
    }

    pub fn toggle_full(&mut self, request_id: &str, cx: &mut Context<Self>) {
        self.state.toggle_full(request_id);
        cx.notify();
    }

    /// The `interaction` topic's signal, or a link that came back.
    pub fn signal(&mut self, cx: &mut Context<Self>) {
        let commands = self.state.signal();
        self.send_all(commands, cx);
    }

    pub fn reconnected(&mut self, cx: &mut Context<Self>) {
        let commands = self.state.reconnected();
        self.send_all(commands, cx);
        cx.notify();
    }

    pub fn apply(&mut self, update: ApprovalsUpdate, cx: &mut Context<Self>) {
        self.state.tick(cx.background_executor().now());
        let (commands, redraw) = match update {
            // A read that changed nothing a card draws redraws nothing: the transcript view is not notified.
            ApprovalsUpdate::Pending { seq, result } => {
                let commands = self.state.on_pending(seq, result);
                (commands, self.state.take_changed())
            }
            ApprovalsUpdate::Answered { request_id, command_id, seq, result } => {
                (self.state.on_answered(&request_id, &command_id, seq, result), true)
            }
        };
        self.send_all(commands, cx);
        if redraw {
            cx.notify();
        }
    }
}
