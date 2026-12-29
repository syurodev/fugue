//! Turns and the answers to the CLI's requests: send, steer, interrupt, resolve and close.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_process::StopProof;
use fugue_transcript::Kind;
use fugue_vendor_contract::{
    busy, require_native, turn_not_running, validate_input, Admit, CloseReason, Controls, Decision, Events, ExitStatus, Input, PeerOwner,
    Session, SlashCommand, TurnRef,
};
use futures::future::BoxFuture;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::events::Cursor;
use super::shared::{detached, lock, Phase, Shared};
use super::start::{begin_stop, ClaudeSession};
use crate::normalizer::grant::ACCEPT_EDITS;
use crate::{capability, control_request, user_message, ControlRequest, INTERRUPT_ID_PREFIX};

/// How long a turn has to end after an interrupt before the session is stopped.
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long an answer may stay without the CLI's echo before the session says so.
const ECHO_TIMEOUT: Duration = Duration::from_secs(5);

fn check(input: &Input) -> Result<(), Error> {
    validate_input(input)?;
    require_native(&input.attachments, &capability())
}

async fn send(shared: Arc<Shared>, input: Input) -> Result<TurnRef, Error> {
    let (turn, uuid) = (shared.new_id()?, shared.new_id()?);
    let line = user_message(&uuid, &input.text, &input.attachments)?;
    let one = shared.write.lock().await;
    {
        let mut state = shared.state();
        match state.phase {
            Phase::Closed => return Err(state.closed_error()),
            Phase::Ready => {}
            _ => return Err(busy()),
        }
        state.phase = Phase::Running;
        state.turn.clone_from(&turn);
        state.turn_done = CancellationToken::new();
        let mut normalizer = lock(&shared.normalizer);
        normalizer.begin_turn(&turn);
        normalizer.register_send(&turn, &uuid);
    }
    if let Err(error) = shared.process.write_line(&line).await {
        let mut state = shared.state();
        let mut normalizer = lock(&shared.normalizer);
        normalizer.unregister_send(&uuid);
        if state.phase == Phase::Running && state.turn == turn {
            state.phase = Phase::Ready;
            state.end_turn();
            normalizer.rollback_turn();
        }
        drop((normalizer, state));
        return Err(shared.write_error(error));
    }
    drop(one);
    let title = lock(&shared.titler).prompt_sent(&input.text);
    if let Some(request) = title {
        super::reader::generate_title(&shared, request);
    }
    Ok(TurnRef { id: turn })
}

async fn steer(shared: Arc<Shared>, turn: TurnRef, input: Input) -> Result<String, Error> {
    let uuid = shared.new_id()?;
    let line = user_message(&uuid, &input.text, &input.attachments)?;
    let _one = shared.write.lock().await;
    {
        let state = shared.state();
        if state.phase == Phase::Closed {
            return Err(state.closed_error());
        }
        if state.phase != Phase::Running || state.turn != turn.id {
            return Err(turn_not_running());
        }
        let mut normalizer = lock(&shared.normalizer);
        // Written after a Stop, the CLI would answer it.
        if normalizer.stop_asked(&turn.id) {
            return Err(turn_not_running());
        }
        normalizer.register_steer(&turn.id, &uuid);
    }
    shared.process.write_line(&line).await.map_err(|error| {
        lock(&shared.normalizer).unregister_steer(&uuid);
        shared.write_error(error)
    })?;
    Ok(uuid)
}

impl Shared {
    /// Notes a Stop of `turn`, under the write lock and before its request. Whether a CLI that was asked to would
    /// cancel a waiting message with it.
    pub(super) fn note_stop(&self, turn: &str) -> bool {
        let listed = self.state().cancel_queued;
        lock(&self.normalizer).note_stop(turn, listed)
    }

    /// The token that is cancelled when the CLI's own turn ends, if one runs that is not `turn`.
    fn own_beside(&self, turn: &str) -> Option<CancellationToken> {
        let mut state = self.state();
        let normalizer = lock(&self.normalizer);
        if normalizer.own_turn().is_empty() || normalizer.own_turn() == turn {
            return None;
        }
        if state.own_done.is_cancelled() {
            state.own_done = CancellationToken::new();
        }
        Some(state.own_done.clone())
    }

    /// The token that is cancelled when `turn` ends; an error when it is not the running one. A turn of the CLI's own
    /// counts only while no message of the host is sent: a Stop of it must not reach the turn of one.
    pub(super) fn running(&self, turn: &TurnRef) -> Result<CancellationToken, Error> {
        let mut guard = self.state();
        let state = &mut *guard;
        match state.phase {
            Phase::Closed => Err(state.closed_error()),
            Phase::Running if state.turn == turn.id => Ok(state.turn_done.clone()),
            Phase::Ready if !turn.id.is_empty() && lock(&self.normalizer).own_turn() == turn.id => {
                if state.own_done.is_cancelled() {
                    state.own_done = CancellationToken::new();
                }
                Ok(state.own_done.clone())
            }
            _ => Err(turn_not_running()),
        }
    }
}

/// Stops the session because a turn did not stop, and says so.
async fn escalate(shared: &Arc<Shared>) -> Error {
    begin_stop(shared);
    shared.stopped.cancelled().await;
    Error::new(Code::DeadlineExceeded, "turn interrupt timed out; session stopped")
}

async fn interrupt(shared: Arc<Shared>, turn: TurnRef) -> Result<(), Error> {
    shared.running(&turn)?;
    let deadline = Instant::now() + INTERRUPT_TIMEOUT;
    let Ok(one) = tokio::time::timeout_at(deadline, shared.write.lock()).await else { return Err(escalate(&shared).await) };
    let done = shared.running(&turn)?;
    // A stop stops everything: a message the CLI still holds is cancelled with it, by a CLI that can. Nothing else
    // goes on in the turn, also when the CLI took a waiting message for it.
    let cancels = shared.note_stop(&turn.id);
    // Behind a turn of the CLI's own both have to end: a dropped message ends its turn first.
    let own = shared.own_beside(&turn.id);
    let line = control_request(&format!("{INTERRUPT_ID_PREFIX}{}", turn.id), &ControlRequest::stop(cancels))?;
    let written = tokio::time::timeout_at(deadline, shared.process.write_line(&line)).await;
    drop(one);
    match written {
        Err(_) => return Err(escalate(&shared).await),
        Ok(Err(_)) => {
            begin_stop(&shared);
            shared.stopped.cancelled().await;
            return Err(Error::new(Code::Internal, "write interrupt control message"));
        }
        Ok(Ok(())) => {}
    }
    let both = async {
        done.cancelled().await;
        if let Some(own) = own {
            own.cancelled().await;
        }
    };
    match tokio::time::timeout_at(deadline, both).await {
        Ok(()) => Ok(()),
        Err(_) => Err(escalate(&shared).await),
    }
}

/// Writes the user's decision on a pending request, at most once.
async fn resolve(shared: Arc<Shared>, request_id: String, decision: Decision, admit: Admit) -> Result<(), Error> {
    if shared.state().withdrawn.contains(&request_id) {
        return Ok(());
    }
    // Held from the last look at the answer to its write: nothing can come between.
    let one = shared.writer().await?;
    let decision = if admit() { decision } else { Decision { failed: true, ..Decision::default() } };
    let (line, echo, edits, reports) = {
        let mut state = shared.state();
        if state.phase == Phase::Closed {
            return Err(state.closed_error());
        }
        // Taken back while this waited for the writer.
        if state.withdrawn.contains(&request_id) {
            return Ok(());
        }
        if state.answered.contains(&request_id) {
            return Err(Error::new(Code::FailedPrecondition, "claude control request already answered"));
        }
        // Held to the end of the line: the reader cannot take another request in between.
        let mut normalizer = lock(&shared.normalizer);
        // Asked again under this id and not yet refused: the refusal answers the id and ends the
        // request, which stays pending for it.
        if state.pending.contains(&request_id) && normalizer.came_again(&request_id) {
            return Ok(());
        }
        if !state.pending.remove(&request_id) {
            return Err(Error::new(Code::FailedPrecondition, "claude control request is not pending"));
        }
        state.answered.insert(&request_id);
        // The CLI changes its mode on this answer and says so only later, if at all.
        let allows = decision.allow && decision.allow_session && !decision.failed && !decision.cancelled;
        let edits = allows && normalizer.grants_edits(&request_id);
        let line = normalizer.control_answer(&request_id, &decision)?;
        // The CLI echoes an accepted answer and not an error answer.
        let echo = (!decision.failed && !decision.cancelled).then(CancellationToken::new);
        if let Some(echo) = &echo {
            state.echoes.insert(request_id.clone(), echo.clone());
        }
        (line, echo, edits, state.mode_reports)
    };
    if let Err(error) = shared.process.write_line(&line).await.map_err(|error| shared.write_error(error)) {
        shared.state().echoes.remove(&request_id);
        return Err(error);
    }
    #[cfg(test)]
    drop(shared.answer_written.lock().await);
    if edits {
        shared.state().infer_mode(ACCEPT_EDITS, reports);
    }
    drop(one);
    if let Some(echo) = echo {
        tokio::spawn(watch_echo(shared, request_id, echo));
    }
    Ok(())
}

/// An answer the CLI never acknowledges is a hung session the user must be able to see.
async fn watch_echo(shared: Arc<Shared>, request_id: String, echo: CancellationToken) {
    tokio::select! {
        biased;
        () = echo.cancelled() => {}
        () = shared.closing.cancelled() => {}
        () = tokio::time::sleep(ECHO_TIMEOUT) => {
            shared.state().echoes.remove(&request_id);
            let observation = lock(&shared.normalizer).unacknowledged_answer(&request_id);
            if let Some(queued) = Cursor::default().queue(observation) {
                shared.publish(queued).await;
            }
        }
    }
}

impl Session for ClaudeSession {
    fn running_turn(&self) -> Option<TurnRef> {
        let state = self.shared.state();
        (state.phase == Phase::Running).then(|| TurnRef { id: state.turn.clone() })
    }

    fn own_turn(&self) -> Option<TurnRef> {
        let turn = lock(&self.shared.normalizer).own_turn().to_owned();
        (!turn.is_empty()).then_some(TurnRef { id: turn })
    }

    fn permission_mode(&self) -> String {
        ClaudeSession::permission_mode(self)
    }

    fn slash_commands(&self) -> Vec<SlashCommand> {
        ClaudeSession::slash_commands(self)
    }

    fn exit_status(&self) -> ExitStatus {
        ClaudeSession::exit_status(self)
    }

    fn send(&self, input: Input) -> BoxFuture<'_, Result<TurnRef, Error>> {
        Box::pin(async move {
            check(&input)?;
            detached(send(Arc::clone(&self.shared), input)).await
        })
    }

    fn interrupt<'a>(&'a self, turn: &'a TurnRef) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(detached(interrupt(Arc::clone(&self.shared), turn.clone())))
    }

    fn steer<'a>(&'a self, turn: &'a TurnRef, input: Input) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move {
            check(&input)?;
            detached(steer(Arc::clone(&self.shared), turn.clone(), input)).await
        })
    }

    fn resolve<'a>(&'a self, request_id: &'a str, decision: Decision, admit: Admit) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(detached(resolve(Arc::clone(&self.shared), request_id.to_owned(), decision, admit)))
    }

    fn close(&self, _reason: CloseReason) -> BoxFuture<'_, Result<StopProof, Error>> {
        Box::pin(async move { self.stop().await.ok_or_else(|| Error::new(Code::Internal, "claude session stop failed")) })
    }

    fn controls(&self) -> Option<&dyn Controls> {
        Some(self)
    }

    fn peer_owner(&self) -> Arc<dyn PeerOwner> {
        Arc::clone(&self.shared) as Arc<dyn PeerOwner>
    }

    fn hold_text(&self, hold: bool) {
        // Under the normalizer's lock, as the reader stamps what it queues and settles the end of the stream.
        let mut normalizer = lock(&self.shared.normalizer);
        normalizer.hold_text(hold);
        if !hold {
            self.shared.dropped.fetch_add(1, Ordering::SeqCst);
            // Settled when the stream ended and not read yet: the answers of it go, the rest stays.
            if let Some(last) = lock(&self.shared.last).as_mut() {
                last.records.retain(|item| !matches!(item.kind, Kind::AssistantMessage | Kind::Reasoning));
            }
        }
    }

    fn take_events(&self) -> Option<Box<dyn Events>> {
        self.events().map(|events| Box::new(events) as Box<dyn Events>)
    }
}
