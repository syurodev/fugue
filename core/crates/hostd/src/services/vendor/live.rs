//! What a running session shares with the callers that must not wait for its actor: the gate of
//! the turn being sent or running, and the stop. A Stop or a Close never queues behind a send, a
//! snapshot or the work at the end of a turn (FUG-613).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::Error;
use fugue_process::StopProof;
use fugue_vendor_contract::{session_closed, turn_not_running, CloseReason, Input, Session, TurnRef};
use tokio::sync::{mpsc, oneshot, watch};

use super::deliver::Claim;
use super::failure::{turn_not_active, Failed};
use super::ports::RequestRelay;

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
        claim: Claim,
        reply: Reply,
    },
    Steer {
        input: Input,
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
    Effort(String),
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
    InterruptFailed { turn: String },
    Closed { reason: CloseReason, proof: Result<StopProof, Error> },
}

#[derive(Default)]
pub(super) struct Gate {
    /// The turn of Fugue's that is running.
    pub(super) turn: Option<String>,
    /// A message is being prepared or handed to the vendor.
    pub(super) sending: bool,
    /// The user stopped the message before its turn was known.
    pub(super) stop_requested: bool,
    /// The turn the user asked to stop: its end is recorded as interrupted.
    pub(super) interrupted: Option<String>,
}

pub(super) struct Live {
    pub(super) session_id: String,
    pub(super) session: Arc<dyn Session>,
    commands: mpsc::Sender<Command>,
    signals: mpsc::Sender<Signal>,
    gate: Mutex<Gate>,
    close: Mutex<Option<CloseReason>>,
    /// Held over a change of mode, model or effort, from the request to its record, so that
    /// the record follows the order the vendor got them in.
    pub(super) changes: tokio::sync::Mutex<()>,
    /// True once the actor ended.
    done: watch::Sender<bool>,
}

impl Live {
    pub(super) fn new(session_id: &str, session: Arc<dyn Session>) -> (Arc<Self>, mpsc::Receiver<Command>, mpsc::Receiver<Signal>) {
        let (commands, inbox) = mpsc::channel(COMMANDS);
        let (signals, stops) = mpsc::channel(SIGNALS);
        let live = Self {
            session_id: session_id.to_owned(),
            session,
            commands,
            signals,
            gate: Mutex::default(),
            close: Mutex::default(),
            changes: tokio::sync::Mutex::default(),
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

    /// Stops the turn the user sees, at once and beside the actor.
    pub(super) fn interrupt(&self, relay: &dyn RequestRelay) -> Result<(), Failed> {
        let turn = {
            let mut gate = self.gate();
            let known = gate.turn.clone();
            let running = known.or_else(|| gate.sending.then(|| self.session.running_turn()).flatten().map(|turn| turn.id));
            match running {
                Some(turn) => {
                    gate.interrupted = Some(turn.clone());
                    turn
                }
                // Not at the vendor yet: the actor does not hand it over, or stops it once it has.
                None if gate.sending => {
                    gate.stop_requested = true;
                    return Ok(());
                }
                None => return Err(turn_not_active()),
            }
        };
        relay.cancel_turn(&self.session_id, &turn);
        self.stop_turn(turn);
        Ok(())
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
            if told != turn_not_running().to_string() && told != session_closed().to_string() {
                let _ = signals.send(Signal::InterruptFailed { turn: id.id }).await;
            }
        });
    }

    /// Stops the process for `reason`, once; the actor records what the stop proved. It goes to
    /// the process directly, so that a send that hangs ends with it.
    pub(super) fn request_close(&self, reason: CloseReason) {
        {
            let mut close = self.close.lock().unwrap_or_else(PoisonError::into_inner);
            if close.is_some() {
                return;
            }
            *close = Some(reason);
        }
        let (session, signals) = (Arc::clone(&self.session), self.signals.clone());
        tokio::spawn(async move {
            let proof = session.close(reason).await;
            let _ = signals.send(Signal::Closed { reason, proof }).await;
        });
    }

    pub(super) fn close_requested(&self) -> Option<CloseReason> {
        *self.close.lock().unwrap_or_else(PoisonError::into_inner)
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
