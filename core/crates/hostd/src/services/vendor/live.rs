//! What a running session shares with the callers that must not wait for its actor: the gate of
//! the turn being sent or running, and the stop. A Stop or a Close never queues behind a send, a
//! snapshot or the work at the end of a turn (FUG-613).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::Error;
use fugue_process::StopProof;
use fugue_vendor_contract::{session_closed, turn_not_running, CloseReason, Input, Session, TurnRef};
use tokio::sync::{mpsc, oneshot, watch, Notify};

use super::decided::Scopes;
use super::deliver::{self, Claim};
use super::failure::{turn_not_active, Failed};
use super::line::Lines;
use super::ports::{Decided, RequestRelay};
use super::send_now::Hurry;
use super::sent::Sent;
use crate::services::sessiontools::{SessionBinding, TokenGrant};

/// Commands queued for a session's actor; a caller beyond them waits.
const COMMANDS: usize = 16;
/// Stop results queued for the actor.
const SIGNALS: usize = 16;

pub(super) type Reply = oneshot::Sender<Result<(), Failed>>;

/// What the actor does, one at a time.
pub(super) enum Command {
    Create(Reply),
    /// `leftover`: a process of the previous run may still be working, and the user is told.
    Resume {
        leftover: bool,
        reply: Reply,
    },
    Ready(Reply),
    Send {
        input: Input,
        sent: Sent,
        claim: Claim,
        /// The context panel's Compact: refused while anything runs.
        compaction: bool,
        reply: Reply,
    },
    /// Records the user's answer to a request of the vendor.
    Decided {
        turn: String,
        decided: Decided,
        reply: Reply,
    },
    Steer {
        input: Input,
        sent: Sent,
        claim: Claim,
        /// The turn the user saw when asking.
        seen: Seen,
        reply: Reply,
    },
    /// Answers once everything queued before is done: whether the session takes controls.
    Admit(Reply),
    /// Records a change the vendor has confirmed.
    Record {
        change: Change,
        reply: Reply,
    },
}

/// A confirmed change of a running session.
pub(super) enum Change {
    /// The mode the session reports.
    Mode,
    Model(String),
    /// The level the session took, and the line the composer shows about it; empty drops one.
    Effort {
        level: String,
        note: String,
    },
}

/// The turn a caller saw running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Seen {
    Turn(String),
    /// A message is on its way to the vendor and its turn has no name yet.
    Starting,
    Nothing,
}

/// The results of stops the actor did not wait for.
pub(super) enum Signal {
    InterruptFailed {
        turn: String,
    },
    /// The vendor runs no turn that the stop could reach.
    StopMissed {
        turn: String,
    },
    Closed {
        reason: CloseReason,
        proof: Result<StopProof, Error>,
    },
}

#[derive(Default)]
pub(super) struct Gate {
    /// The turn of Fugue's that is running.
    pub(super) turn: Option<String>,
    /// The actor holds a turn open, one of the vendor's own included.
    pub(super) open_turns: bool,
    /// The open turn the vendor began by itself, which a Stop can reach.
    pub(super) own: Option<String>,
    /// That turn once it was asked to stop: what it asked is answered no more.
    pub(super) own_stopped: Option<String>,
    /// A message is being prepared or handed to the vendor.
    pub(super) sending: bool,
    /// The user stopped the message before its turn was known.
    pub(super) stop_requested: bool,
    /// The turn the user asked to stop: its end is recorded as interrupted.
    pub(super) interrupted: Option<String>,
    /// The turn of each cancel of queued messages that has not failed: that turn is being
    /// stopped, and takes no more. Its end is recorded as the vendor reports it.
    pub(super) withdrawn: Vec<String>,
    /// The subagents that have asked and still run.
    pub(super) asks: Scopes,
}

pub(super) struct Live {
    pub(super) session_id: String,
    pub(super) session: Arc<dyn Session>,
    commands: mpsc::Sender<Command>,
    signals: mpsc::Sender<Signal>,
    gate: Mutex<Gate>,
    close: Mutex<Option<CloseReason>>,
    /// The host is stopping, also when the session was already closing for another reason.
    host_stop: AtomicBool,
    /// Told at every stop of a message and every close.
    cut: Notify,
    /// The lines in which the changes of this run are sent.
    pub(super) lines: Lines,
    /// What Send now reads of the waiting messages.
    pub(super) hurry: Hurry,
    /// The token of this run's Fugue tools, when it has them.
    grant: Option<TokenGrant>,
    /// True once the actor ended.
    done: watch::Sender<bool>,
}

impl Live {
    pub(super) fn new(
        session_id: &str,
        session: Arc<dyn Session>,
        grant: Option<TokenGrant>,
    ) -> (Arc<Self>, mpsc::Receiver<Command>, mpsc::Receiver<Signal>) {
        let (commands, inbox) = mpsc::channel(COMMANDS);
        let (signals, stops) = mpsc::channel(SIGNALS);
        let live = Self {
            session_id: session_id.to_owned(),
            session,
            commands,
            signals,
            gate: Mutex::default(),
            close: Mutex::default(),
            host_stop: AtomicBool::new(false),
            cut: Notify::new(),
            lines: Lines::default(),
            hurry: Hurry::default(),
            grant,
            done: watch::Sender::new(false),
        };
        (Arc::new(live), inbox, stops)
    }

    pub(super) fn gate(&self) -> MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `command` and waits for the actor's answer; `None` when the actor ended first.
    pub(super) async fn call(&self, command: impl FnOnce(Reply) -> Command) -> Option<Result<(), Failed>> {
        let (reply, answer) = oneshot::channel();
        self.commands.send(command(reply)).await.ok()?;
        answer.await.ok()
    }

    /// What a caller of this moment sees running.
    pub(super) fn seen_turn(&self) -> Seen {
        let gate = self.gate();
        if let Some(turn) = &gate.turn {
            return Seen::Turn(turn.clone());
        }
        match gate.sending.then(|| self.session.running_turn()) {
            Some(Some(turn)) => Seen::Turn(turn.id),
            Some(None) => Seen::Starting,
            None => Seen::Nothing,
        }
    }

    /// The turn that runs, also one the vendor is only now taking a message for.
    fn running_in(&self, gate: &Gate) -> Option<String> {
        gate.turn.clone().or_else(|| gate.sending.then(|| self.session.running_turn()).flatten().map(|turn| turn.id))
    }

    /// The turn that runs and that the user has not asked to stop: a stop wins over everything else asked of it.
    pub(super) fn unstopped_turn(&self) -> Result<String, Failed> {
        let gate = self.gate();
        let turn = self.running_in(&gate).ok_or_else(turn_not_active)?;
        let stopping = gate.stop_requested || gate.interrupted.as_ref() == Some(&turn) || gate.withdrawn.contains(&turn);
        if stopping {
            return Err(deliver::stopped());
        }
        Ok(turn)
    }

    /// Marks the running turn as one whose queued messages are being cancelled, and ends what it
    /// asked as a stop does. `None` when the message being sent is not at the vendor yet: it is
    /// then kept back.
    pub(super) fn withdraw(&self, relay: &dyn RequestRelay) -> Result<Option<String>, Failed> {
        // What the subagents asked ends with the mark, under one lock.
        let (turn, asks) = {
            let mut gate = self.gate();
            match self.running_in(&gate) {
                Some(turn) => {
                    gate.withdrawn.retain(|marked| *marked == turn);
                    gate.withdrawn.push(turn.clone());
                    (turn, gate.asks.take())
                }
                None if gate.sending => {
                    gate.stop_requested = true;
                    self.cut.notify_waiters();
                    let asks = gate.asks.take();
                    drop(gate);
                    self.end_scopes(asks, relay);
                    return Ok(None);
                }
                None => return Err(turn_not_active()),
            }
        };
        relay.withdraw_turn(&self.session_id, &turn);
        self.end_scopes(asks, relay);
        Ok(Some(turn))
    }

    /// The cancel never reached the vendor: its mark goes, and those of other cancels stay.
    pub(super) fn not_withdrawn(&self, turn: &str) {
        let mut gate = self.gate();
        if let Some(at) = gate.withdrawn.iter().position(|marked| marked == turn) {
            gate.withdrawn.remove(at);
        }
    }

    /// Stops the turn the user sees, at once and beside the actor.
    pub(super) fn interrupt(&self, relay: &dyn RequestRelay) -> Result<(), Failed> {
        let (turn, asks, own) = {
            let mut gate = self.gate();
            match self.running_in(&gate) {
                Some(turn) => {
                    gate.interrupted = Some(turn.clone());
                    (turn, gate.asks.take(), false)
                }
                // Not at the vendor yet: the actor does not hand it over, or stops it once it has.
                // The vendor's own turn may run meanwhile, and the same press stops it too.
                None if gate.sending => {
                    gate.stop_requested = true;
                    self.cut.notify_waiters();
                    let asks = gate.asks.take();
                    drop(gate);
                    self.end_scopes(asks, relay);
                    self.stop_own(relay);
                    return Ok(());
                }
                None => {
                    let turn = gate.own.clone().ok_or_else(turn_not_active)?;
                    gate.own_stopped = Some(turn.clone());
                    (turn, gate.asks.take(), true)
                }
            }
        };
        // The turn last: the relay remembers so many cancellations, and the scopes may be more.
        self.end_scopes(asks, relay);
        // Of the vendor's own turn only what waits is taken back: the stop may miss it, and it then asks again.
        // While the stop holds, the gate refuses it.
        if own {
            relay.withdraw_turn(&self.session_id, &turn);
        } else {
            relay.cancel_turn(&self.session_id, &turn);
        }
        self.stop_turn(turn);
        Ok(())
    }

    /// Stops the vendor's own turn, once, when no Stop reached it yet.
    pub(super) fn stop_own(&self, relay: &dyn RequestRelay) {
        let turn = {
            let mut gate = self.gate();
            let Some(turn) = gate.own.clone().filter(|turn| gate.own_stopped.as_ref() != Some(turn)) else { return };
            gate.own_stopped = Some(turn.clone());
            turn
        };
        relay.withdraw_turn(&self.session_id, &turn);
        self.stop_turn(turn);
    }

    /// Asks the vendor to stop `turn`; the actor hears only of a failure.
    pub(super) fn stop_turn(&self, turn: String) {
        let (session, signals) = (Arc::clone(&self.session), self.signals.clone());
        tokio::spawn(async move {
            let id = TurnRef { id: turn };
            let Err(err) = session.interrupt(&id).await else { return };
            // A turn that ended by itself needs nothing: its end is on the way. Nor does one of a
            // session that is closing, whose close records it.
            let told = err.to_string();
            if told == turn_not_running().to_string() {
                let _ = signals.send(Signal::StopMissed { turn: id.id }).await;
            } else if told != session_closed().to_string() {
                let _ = signals.send(Signal::InterruptFailed { turn: id.id }).await;
            }
        });
    }

    /// Stops the process for `reason`, once; the actor records what the stop proved. It goes to
    /// the process directly, so that a send that hangs ends with it.
    pub(super) fn request_close(&self, reason: CloseReason) {
        if reason == CloseReason::HostStop {
            self.host_stop.store(true, Ordering::Release);
            self.cut.notify_waiters();
        }
        {
            let mut close = self.close.lock().unwrap_or_else(PoisonError::into_inner);
            if close.is_some() {
                return;
            }
            *close = Some(reason);
        }
        self.revoke_token();
        self.cut.notify_waiters();
        let (session, signals) = (Arc::clone(&self.session), self.signals.clone());
        tokio::spawn(async move {
            let proof = session.close(reason).await;
            let _ = signals.send(Signal::Closed { reason, proof }).await;
        });
    }

    /// Ends this run's token; a later run of the session has its own.
    pub(super) fn revoke_token(&self) {
        if let Some(grant) = &self.grant {
            grant.revoke();
        }
    }

    /// The user sends this run a message, which starts the count of denied writes anew.
    pub(super) fn user_spoke(&self) {
        if let Some(grant) = &self.grant {
            grant.user_spoke();
        }
    }

    /// Whether the binding came from the token of this very run.
    pub(super) fn minted(&self, binding: &SessionBinding) -> bool {
        self.grant.as_ref().is_some_and(|grant| grant.covers(binding))
    }

    pub(super) fn close_requested(&self) -> Option<CloseReason> {
        *self.close.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends once `holds` is true, which is asked again at every stop and close.
    async fn until(&self, holds: impl Fn(&Self) -> bool) {
        loop {
            let told = self.cut.notified();
            tokio::pin!(told);
            // Listening before it asks, so that nothing is told between the two.
            told.as_mut().enable();
            if holds(self) {
                return;
            }
            told.await;
        }
    }

    /// Ends once the message being prepared will not be sent: a stop or a close.
    pub(super) async fn send_given_up(&self) {
        self.until(|live| live.gate().stop_requested || live.close_requested().is_some()).await;
    }

    /// Ends once the host is stopping.
    pub(super) async fn host_stops(&self) {
        self.until(|live| live.host_stop.load(Ordering::Acquire)).await;
    }

    pub(super) fn finished(&self) {
        self.done.send_replace(true);
    }

    pub(super) async fn wait(&self) {
        let mut done = self.done.subscribe();
        // The sender lives as long as `self`.
        let _ = done.wait_for(|done| *done).await;
    }
}
