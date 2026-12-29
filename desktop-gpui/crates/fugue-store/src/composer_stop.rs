//! The Stop button. It is tracked apart from the text writes of `composer_write.rs`: a send or steer the host is slow
//! with, or repeats, must not take Stop away.
//!
//! It is offered while a turn runs, and also while a Send of the session is on its way (FUG-696): the host says
//! `running` only once the vendor has the message, and takes a Stop before that. A Send answered within [`STOP_AFTER`]
//! shows no button. A Send given up on without an answer (`deadline_exceeded`) may still be delivered, so Stop stays
//! until the state reads running, a new write starts or the host's [`DELIVERY_LIMIT`] has passed. Only the composer
//! that sent knows of its Send, so another window offers Stop when the turn runs. A start has no session to name yet. A
//! Send that resumes a stopped session has none the host could stop until the session is ready again, and offers Stop
//! from then on.

use std::time::Duration;

use fugue_hostlink::{ComposerCommand, RpcFailure};
use gpui::Context;

use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Effect, Op, Target};
use crate::composer_words::{without_message, STOP_TOO_EARLY};

/// How long a Send is on its way before Stop is offered for it, so that a quick one does not flash the button.
pub(crate) const STOP_AFTER: Duration = Duration::from_millis(400);
/// How long the host takes over one delivery at most.
pub(crate) const DELIVERY_LIMIT: Duration = Duration::from_secs(120);

impl ComposerState {
    /// Stop is offered: a turn runs, or a Send has been on its way for a while.
    pub fn stoppable(&self) -> bool {
        self.working() || self.sending_slowly()
    }

    /// What Stop would stop, in words: a turn that runs, or else the message on its way.
    pub fn stop_label(&self) -> &'static str {
        if self.working() {
            "Stop the running turn"
        } else {
            "Stop sending"
        }
    }

    fn sending_slowly(&self) -> bool {
        let Target::Session(id) = &self.target else { return false };
        // Only a live session: a stopped one the Send resumes takes no Stop yet.
        let slow = self.inflight.get(id).is_some_and(|w| w.op == Op::Send && w.slow);
        self.info().is_some_and(|info| info.state == "ready") && (slow || self.lingering.contains_key(id))
    }

    /// Notes the id the Send of `session` left under; `false` when none is in flight. A repeat keeps what is known.
    pub(crate) fn sent_as(&mut self, session: &str, command_id: &str) -> bool {
        let Some(write) = self.inflight.get_mut(session).filter(|w| w.op == Op::Send) else { return false };
        command_id.clone_into(&mut write.sent_as);
        true
    }

    /// [`STOP_AFTER`] passed since that call left. A later Send of the session is not the one.
    pub(crate) fn send_is_slow(&mut self, session: &str, command_id: &str) {
        if let Some(write) = self.inflight.get_mut(session).filter(|w| w.sent_as == command_id) {
            write.slow = true;
        }
    }

    /// The host's limit for the Send that left under `command_id` passed: nothing of it is on its way any more.
    pub(crate) fn send_over(&mut self, session: &str, command_id: &str) {
        if self.lingering.get(session).is_some_and(|sent| sent == command_id) {
            self.lingering.remove(session);
        }
    }

    /// Whether this is the first time the Send in flight for `session` leaves.
    fn first_departure(&self, session: &str) -> bool {
        self.inflight.get(session).is_some_and(|w| w.resends == 0)
    }

    /// The Stop button and Escape. `None` when there is nothing to stop or a Stop is on its way.
    pub fn interrupt(&mut self, fresh: &str) -> Option<ComposerCommand> {
        let Target::Session(id) = self.target.clone() else { return None };
        if !self.stoppable() || !self.stops.insert(id.clone()) {
            return None;
        }
        if !self.working() {
            self.early_stops.insert(id.clone());
        }
        self.error = None;
        self.note = None;
        Some(ComposerCommand::Interrupt { command_id: fresh.to_owned(), session_id: id })
    }

    /// A Stop of the shown session is on its way.
    pub fn stopping(&self) -> bool {
        self.busy_with(Op::Interrupt)
    }

    pub(crate) fn on_stopped(&mut self, session_id: &str, result: Result<(), RpcFailure>) -> Effect {
        let mut effect = Effect::default();
        let early = self.early_stops.remove(session_id);
        if !self.stops.remove(session_id) {
            return effect;
        }
        match result {
            // What changed is read at once; the topic's signal would come anyway, a moment later.
            Ok(()) if self.target == Target::Session(session_id.to_owned()) => effect.commands = self.signal(),
            Ok(()) => {}
            // Pressed during a Send, and the host had no turn and no message of it in hand yet. A Send that has
            // ended meanwhile says for itself how it went.
            Err(failure) if early && failure.code == "vendor.turn_not_active" => {
                let on_its_way = self.inflight.get(session_id).is_some_and(|w| w.op == Op::Send);
                if on_its_way || self.lingering.contains_key(session_id) {
                    self.said = None;
                    self.error = Some((session_id.to_owned(), STOP_TOO_EARLY.to_owned()));
                }
            }
            Err(failure) => {
                self.said = None;
                self.error = Some((session_id.to_owned(), without_message(&failure.code).to_owned()));
            }
        }
        effect
    }
}

impl ComposerStore {
    /// Waits [`STOP_AFTER`] on a Send that leaves, then offers Stop if it is still on its way, until the host's limit
    /// for its delivery.
    pub(crate) fn arm_stop(&mut self, command: &ComposerCommand, cx: &mut Context<Self>) {
        let ComposerCommand::Send { command_id, session_id, .. } = command else { return };
        if !self.state.sent_as(session_id, command_id) {
            return;
        }
        let (session, sent) = (session_id.clone(), command_id.clone());
        // A repeat is of the same delivery, whose limit counts from the first call.
        let limited = self.state.first_departure(&session);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STOP_AFTER).await;
            let told = this.update(cx, |store, cx| {
                store.state.send_is_slow(&session, &sent);
                cx.notify();
            });
            if !limited || told.is_err() {
                return;
            }
            cx.background_executor().timer(DELIVERY_LIMIT - STOP_AFTER).await;
            this.update(cx, |store, cx| {
                store.state.send_over(&session, &sent);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
