//! The Stop button. It is tracked apart from the text writes of `composer_write.rs`: a send or steer the host is slow
//! with, or repeats, must not take Stop away.
//!
//! It is offered while a turn runs, and also while a Send of the session is on its way (FUG-696): the host says
//! `running` only once the vendor has the message, and takes a Stop before that. A Send answered within [`STOP_AFTER`]
//! shows no button. A Send given up on without an answer (`deadline_exceeded`, or a lost connection) may still be
//! delivered, so Stop stays for it. Each delivery has one [`Delivery`] record: it ends when the host answers, a Stop is
//! taken, another write starts, the session is seen running, or [`OFFER_LIMIT`] has passed since it first left. A
//! composer that is let go hands the record on with that limit. The windows on one session share its composer, so each
//! offers Stop. A start has no session to name yet. A Send that resumes a stopped session has none the host could stop
//! until the session is ready again, and offers Stop from then on.
//!
//! [`OFFER_LIMIT`] covers the host's limits for a Send to a live session. One that resumes a session has the resume and
//! the account check ahead of them, so there the host may still be delivering when the offer ends. A turn that starts
//! and ends with no state read in between is not seen: a button left for that Send can then stop a newer turn.

use std::time::{Duration, Instant};

use fugue_hostlink::{ComposerCommand, RpcFailure};
use gpui::Context;

use crate::composer::ComposerStore;
use crate::composer_model::{ComposerState, Effect, Op, Target};
use crate::composer_words::{without_message, STOP_FAILED, STOP_TOO_EARLY};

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
    /// When [`OFFER_LIMIT`] is over, for a composer that takes the record over.
    ends_at: Option<Instant>,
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
        let delivery = Delivery { command_id: command_id.to_owned(), phase: Phase::Sent, unanswered: false, ends_at: None };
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

    /// A write of `session` starts under `command_id`: a repeat by hand keeps its delivery, unless that expired; the
    /// new departure then has a limit of its own. Anything else ends it.
    pub(crate) fn write_starts(&mut self, session: &str, command_id: &str) {
        match self.delivery(session, command_id).filter(|d| d.phase != Phase::Expired) {
            Some(delivery) => delivery.unanswered = false,
            None => {
                self.deliveries.remove(session);
            }
        }
    }

    /// The Send of `session` is over here, with `failure` when it was refused or lost.
    pub(crate) fn send_answered(&mut self, session: &str, failure: Option<&str>) {
        let Some(delivery) = self.deliveries.get_mut(session) else { return };
        // A dropped connection answers `unavailable` before `reconnected` comes; a quick one never reached the host.
        let lost = failure == Some("unavailable") && delivery.phase != Phase::Sent;
        if lost || failure == Some("deadline_exceeded") {
            delivery.unanswered = true;
        } else {
            self.deliveries.remove(session);
        }
    }

    /// The host took a Stop of `session`: nothing is left to offer it for. A Send still awaited keeps its record, so
    /// that an automatic repeat of it offers none again.
    fn stop_taken(&mut self, session: &str) {
        if !self.inflight.get(session).is_some_and(|w| w.op == Op::Send) {
            self.deliveries.remove(session);
        } else if let Some(delivery) = self.deliveries.get_mut(session) {
            delivery.phase = Phase::Expired;
        }
    }

    /// What a composer that is let go hands on of its Send: nothing once no Stop could be offered for it.
    pub(crate) fn take_delivery(&mut self, session: &str) -> Option<Delivery> {
        let delivery = self.deliveries.remove(session)?;
        matches!(delivery.phase, Phase::Sent | Phase::Slow).then_some(Delivery { unanswered: true, ..delivery })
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

    /// A Stop's failure. It never takes the place of a line already there, which may be all that is known of a Send.
    fn stop_says(&mut self, session: &str, code: &str) {
        if self.error.is_none() {
            self.said = None;
            self.error = Some((session.to_owned(), code.to_owned()));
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
        // A warning that a message may have arrived stays; anything else shown is dealt with by pressing Stop.
        let lost = self.deliveries.get(&id).is_some_and(|d| d.unanswered);
        self.error.take_if(|(_, code)| match code.as_str() {
            "deadline_exceeded" | "vendor.delivery_unknown" => false,
            "unavailable" => !lost,
            _ => true,
        });
        self.note = None;
        // At once: the repeat may leave before the Stop is answered.
        self.stop_repeats(&id);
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
        if result.is_ok() {
            self.stop_taken(session_id);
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
                    self.stop_says(session_id, STOP_TOO_EARLY);
                }
            }
            Err(failure) => {
                // `canceled` is worded for a message held back; of a Stop it means the request itself.
                let code = if failure.code == "canceled" { STOP_FAILED } else { without_message(&failure.code) };
                self.stop_says(session_id, code);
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
        if let Some(delivery) = self.state.delivery(session_id, command_id) {
            delivery.ends_at = Some(cx.background_executor().now() + OFFER_LIMIT);
        }
        self.arm_expiry(session_id, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STOP_AFTER).await;
            this.update(cx, |store, cx| {
                store.state.send_is_slow(&session, &sent);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Ends the offer for the delivery of `session` when its limit is over: armed at its departure, and again by a
    /// composer that takes it over.
    pub(crate) fn arm_expiry(&mut self, session: &str, cx: &mut Context<Self>) {
        let Some(delivery) = self.state.deliveries.get(session) else { return };
        let Some(ends_at) = delivery.ends_at else { return };
        let (session, sent) = (session.to_owned(), delivery.command_id.clone());
        let left = ends_at.saturating_duration_since(cx.background_executor().now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(left).await;
            this.update(cx, |store, cx| {
                store.state.send_over(&session, &sent);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
