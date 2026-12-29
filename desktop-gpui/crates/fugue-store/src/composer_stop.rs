//! The Stop button. It is tracked apart from the text writes of `composer_write.rs`: a send or steer the host is slow
//! with, or repeats, must not take Stop away.
//!
//! It is offered while a turn runs, and also while a Send of the session is on its way (FUG-696): the host says
//! `running` only once the vendor has the message, and takes a Stop before that. A Send answered within [`STOP_AFTER`]
//! shows no button. A Send given up on without an answer (`deadline_exceeded`, or a lost connection) may still be
//! delivered, so Stop stays for it. Each delivery has one [`Delivery`] record: it ends when the host answers, another
//! write starts, the session is seen running, or [`OFFER_LIMIT`] has passed since it first left. That limit is an upper
//! bound on the host's own, not its deadline. Only the composer that sent knows of its Send, so another window offers
//! Stop when the turn runs. A start has no session to name yet. A Send that resumes a stopped session has none the host
//! could stop until the session is ready again, and offers Stop from then on.

use std::time::Duration;

use fugue_hostlink::{ComposerCommand, RpcFailure};
use gpui::Context;

use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Effect, Op, Target};
use crate::composer_words::{without_message, STOP_CANCELED, STOP_TOO_EARLY};

/// How long a Send is on its way before Stop is offered for it, so that a quick one does not flash the button.
pub(crate) const STOP_AFTER: Duration = Duration::from_millis(400);
/// The host's limit for one delivery to the vendor.
const HOST_DELIVERY_LIMIT: Duration = Duration::from_secs(120);
/// What the host takes at most for the start snapshot, before that limit begins.
const HOST_SNAPSHOT_CAP: Duration = Duration::from_secs(10);
/// For the way to the host and its bookkeeping ahead of the snapshot.
const TRANSIT_MARGIN: Duration = Duration::from_secs(10);
/// How long after a Send first left Stop may still be offered for it.
pub(crate) const OFFER_LIMIT: Duration = HOST_DELIVERY_LIMIT.saturating_add(HOST_SNAPSHOT_CAP).saturating_add(TRANSIT_MARGIN);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Left, and quick so far.
    Sent,
    /// On its way for [`STOP_AFTER`].
    Slow,
    /// The session was seen running since: the state says when Stop is offered.
    Running,
    /// [`OFFER_LIMIT`] has passed.
    Expired,
}

/// One Send of a session, under the command id its repeats keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Delivery {
    command_id: String,
    phase: Phase,
    /// No answer is awaited any more, and none said how it went.
    unanswered: bool,
}

impl Delivery {
    fn offers_stop(&self) -> bool {
        match self.phase {
            Phase::Sent => self.unanswered,
            Phase::Slow => true,
            Phase::Running | Phase::Expired => false,
        }
    }
}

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
        self.info().is_some_and(|info| info.state == "ready") && self.deliveries.get(id).is_some_and(Delivery::offers_stop)
    }

    /// Notes that the Send in flight for `session` left under `command_id`. `true` when this is a delivery not known
    /// yet, whose timers are to be armed; a repeat keeps what is known.
    pub(crate) fn departed(&mut self, session: &str, command_id: &str) -> bool {
        let sending = self.inflight.get(session).is_some_and(|w| w.op == Op::Send);
        if !sending || self.deliveries.get(session).is_some_and(|d| d.command_id == command_id) {
            return false;
        }
        let delivery = Delivery { command_id: command_id.to_owned(), phase: Phase::Sent, unanswered: false };
        self.deliveries.insert(session.to_owned(), delivery);
        true
    }

    fn delivery(&mut self, session: &str, command_id: &str) -> Option<&mut Delivery> {
        self.deliveries.get_mut(session).filter(|d| d.command_id == command_id)
    }

    /// [`STOP_AFTER`] passed since that delivery left.
    pub(crate) fn send_is_slow(&mut self, session: &str, command_id: &str) {
        if let Some(delivery) = self.delivery(session, command_id).filter(|d| d.phase == Phase::Sent) {
            delivery.phase = Phase::Slow;
        }
    }

    /// [`OFFER_LIMIT`] passed since that delivery left.
    pub(crate) fn send_over(&mut self, session: &str, command_id: &str) {
        if let Some(delivery) = self.delivery(session, command_id).filter(|d| d.phase != Phase::Running) {
            delivery.phase = Phase::Expired;
        }
    }

    /// A write of `session` starts under `command_id`: a repeat by hand keeps its delivery, anything else ends it.
    pub(crate) fn write_starts(&mut self, session: &str, command_id: &str) {
        match self.delivery(session, command_id) {
            Some(delivery) => delivery.unanswered = false,
            None => {
                self.deliveries.remove(session);
            }
        }
    }

    /// The Send of `session` is over here: `unanswered` when nothing said how it went.
    pub(crate) fn send_answered(&mut self, session: &str, unanswered: bool) {
        match self.deliveries.get_mut(session) {
            Some(delivery) if unanswered => delivery.unanswered = true,
            _ => {
                self.deliveries.remove(session);
            }
        }
    }

    /// The connection was lost: no Send in flight will be answered, and the host may still deliver each.
    pub(crate) fn sends_unanswered(&mut self) {
        self.deliveries.values_mut().for_each(|d| d.unanswered = true);
    }

    /// The session was seen running: its Send has arrived, and a Stop refused before that says nothing any more.
    pub(crate) fn seen_running(&mut self, session: &str) {
        if let Some(delivery) = self.deliveries.get_mut(session) {
            delivery.phase = Phase::Running;
        }
        if self.error.as_ref().is_some_and(|(k, code)| k == session && code == STOP_TOO_EARLY) {
            self.error = None;
        }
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
                let delivery = self.deliveries.get(session_id);
                let awaited = self.inflight.get(session_id).is_some_and(|w| w.op == Op::Send);
                let arrived = delivery.is_some_and(|d| d.phase == Phase::Running);
                if !arrived && (awaited || delivery.is_some_and(|d| d.unanswered)) {
                    self.said = None;
                    self.error = Some((session_id.to_owned(), STOP_TOO_EARLY.to_owned()));
                }
            }
            Err(failure) => {
                // `canceled` is worded for a message held back; of a Stop it means the request itself.
                let code = if failure.code == "canceled" { STOP_CANCELED } else { without_message(&failure.code) };
                self.said = None;
                self.error = Some((session_id.to_owned(), code.to_owned()));
            }
        }
        effect
    }
}

impl ComposerStore {
    /// Arms the two timers of a Send that leaves for the first time: Stop is offered once it has been on its way for
    /// [`STOP_AFTER`], until [`OFFER_LIMIT`].
    pub(crate) fn arm_stop(&mut self, command: &ComposerCommand, cx: &mut Context<Self>) {
        let ComposerCommand::Send { command_id, session_id, .. } = command else { return };
        if !self.state.departed(session_id, command_id) {
            return;
        }
        let (session, sent) = (session_id.clone(), command_id.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STOP_AFTER).await;
            let told = this.update(cx, |store, cx| {
                store.state.send_is_slow(&session, &sent);
                cx.notify();
            });
            if told.is_err() {
                return;
            }
            cx.background_executor().timer(OFFER_LIMIT.saturating_sub(STOP_AFTER)).await;
            this.update(cx, |store, cx| {
                store.state.send_over(&session, &sent);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
