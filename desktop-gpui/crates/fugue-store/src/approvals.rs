//! The approvals store: a GPUI model over `ApprovalsState` that sends the user's clicks to the link as commands and folds the
//! answers back in (FUG-416). The transcript view observes it and never sees the hostlink. The rules are in
//! `approvals_model.rs`, the wording of a failure in `approvals_words.rs`.

use fugue_hostlink::{approvals_refused, ApprovalsCommand, ApprovalsUpdate, Command, Handle};
use gpui::Context;

use crate::approvals_model::ApprovalsState;

pub struct ApprovalsStore {
    state: ApprovalsState,
    /// `None` in demo mode: nothing is sent.
    host: Option<Handle>,
}

impl ApprovalsStore {
    pub fn new(host: Option<Handle>) -> Self {
        Self { state: ApprovalsState::default(), host }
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
        if let Some(command) = self.state.answer(request_id, action_id, &Self::fresh()) {
            self.send_all(vec![command], cx);
        }
        cx.notify();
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
