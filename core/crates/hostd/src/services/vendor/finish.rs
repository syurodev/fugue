//! How a turn is cut short and how a session ends: vault locks, stop results, a requested close,
//! a process that exits by itself and a journal that cannot be written. The port of
//! `vendor_session_lifecycle.go`, `vendor_actor_failure.go`, `vendor_settle.go` and
//! `vendor_exit_notice.go`.

use fugue_platform::errcode::{Code, Error};
use fugue_process::{StopProof, StopStatus};
use fugue_transcript::{Content, Kind, Metadata, NoticeContent, NoticeMetadata};
use fugue_vendor_contract::{transition, CloseReason, Fact, FactKind, SessionState, WaitingReason};
use fugue_vendorstore::Event;

use super::actor::{Actor, Fault, SESSION_CLOSED, STATE_CHANGED, TURN_ENDED};
use super::live::Signal;
use super::lost::lost_runs;
use crate::config::LogLevel;

const PROCESS_EXITED: &str = "VendorProcessExited";
const EXIT_NOTICE: &str = "vendor_exit";
/// The newest part of the vendor's stderr kept in an exit notice.
const STDERR_TAIL: usize = 4 * 1024;

fn status(proved: bool) -> &'static str {
    if proved {
        StopStatus::Proved.as_str()
    } else {
        StopStatus::Unknown.as_str()
    }
}

/// Whether the stop proves that the whole tree is gone.
pub(super) fn tree_gone(proof: &Result<StopProof, Error>) -> bool {
    proof.as_ref().is_ok_and(|proof| proof.status == StopStatus::Proved || proof.tree_confirmed_gone())
}

/// The newest `limit` bytes of `text`, from a character boundary on.
pub(super) fn tail(text: &str, limit: usize) -> &str {
    let mut start = text.len().saturating_sub(limit);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    text.get(start..).unwrap_or_default().trim()
}

impl Actor {
    pub(super) async fn vault_changed(&mut self) -> Result<(), Fault> {
        let waiting = self.state.kind == SessionState::Waiting && self.state.reason == Some(WaitingReason::VaultLocked);
        if self.unlocked() {
            return if waiting { self.note_transition(FactKind::Unlocked, None).await } else { Ok(()) };
        }
        // A detached session takes nothing until it is resumed, so it has nothing to wait with.
        if waiting || self.state.kind == SessionState::Detached {
            return Ok(());
        }
        if let Some(turn) = self.fugue_turn() {
            if self.vault_interrupt.as_ref() != Some(&turn) {
                self.vault_interrupt = Some(turn.clone());
                self.live.stop_turn(turn);
            }
            return Ok(());
        }
        if self.state.kind == SessionState::Waiting {
            return Ok(());
        }
        self.note_transition(FactKind::Wait, Some(WaitingReason::VaultLocked)).await
    }

    pub(super) async fn signal(&mut self, signal: Signal) -> Result<(), Fault> {
        match signal {
            Signal::Closed { reason, proof } => self.closed(reason, proof).await,
            Signal::InterruptFailed { turn } => self.interrupt_failed(&turn).await,
        }
    }

    /// A turn whose stop failed: what it did is unknown.
    async fn interrupt_failed(&mut self, turn: &str) -> Result<(), Fault> {
        let user = {
            let gate = self.live.gate();
            if gate.turn.as_deref() != Some(turn) {
                return Ok(());
            }
            gate.interrupted.as_deref() == Some(turn)
        };
        if self.vault_interrupt.as_deref() == Some(turn) {
            self.live.gate().turn = None;
            return self.end_vault_locked(turn, "unknown", FactKind::TurnUnknown, Some(WaitingReason::VaultLocked)).await;
        }
        if !user {
            return Ok(());
        }
        let next = self.next_state(FactKind::TurnUnknown, None)?;
        let mut ended = Event::new(TURN_ENDED);
        ended.turn_id = turn.to_owned();
        "unknown".clone_into(&mut ended.outcome);
        SessionState::Detached.as_str().clone_into(&mut ended.state);
        self.append(ended).await?;
        self.state = next;
        {
            let mut gate = self.live.gate();
            (gate.turn, gate.interrupted) = (None, None);
        }
        self.close_turn(turn);
        Ok(())
    }

    pub(super) async fn end_interrupted(&mut self, turn: &str, outcome: &str, fact: FactKind) -> Result<(), Fault> {
        let next = self.next_state(fact, None)?;
        let mut ended = Self::state_event(next);
        TURN_ENDED.clone_into(&mut ended.kind);
        ended.turn_id = turn.to_owned();
        outcome.clone_into(&mut ended.outcome);
        self.append(ended).await?;
        self.state = next;
        self.close_turn(turn);
        Ok(())
    }

    pub(super) async fn end_vault_locked(
        &mut self,
        turn: &str,
        outcome: &str,
        fact: FactKind,
        reason: Option<WaitingReason>,
    ) -> Result<(), Fault> {
        let mut next = self.next_state(fact, reason)?;
        if next.kind != SessionState::Waiting || next.reason != Some(WaitingReason::VaultLocked) {
            let wait = Fact { kind: FactKind::Wait, reason: Some(WaitingReason::VaultLocked), code: "" };
            next = transition(next, wait).map_err(|err| Fault::write("transition", "", &err))?.0;
        }
        let mut ended = Self::state_event(next);
        TURN_ENDED.clone_into(&mut ended.kind);
        ended.turn_id = turn.to_owned();
        outcome.clone_into(&mut ended.outcome);
        self.append(ended).await?;
        self.state = next;
        self.vault_interrupt = None;
        self.close_turn(turn);
        // The vault may have been unlocked while the turn was still ending: that change found
        // nothing waiting, and no other one follows.
        if self.unlocked() {
            self.transition(FactKind::Unlocked, None).await?;
        }
        Ok(())
    }

    /// Marks unknown every run and tool call the gone process left not ended. It is metadata
    /// only, so a locked vault does not hold it back.
    pub(super) async fn settle(&mut self) -> Result<(), Fault> {
        let records = self.host.transcripts.records();
        let events = lost_runs(records, &self.info.id, self.settled).await.map_err(|err| Fault::write("settle", "", &err))?;
        for event in events {
            self.append(event).await?;
        }
        // Only now: a settle that failed half way reads everything again.
        self.settled = self.sequence;
        Ok(())
    }

    fn note_stop(&mut self, proof: &Result<StopProof, Error>) {
        self.stop_proved = tree_gone(proof);
        if !self.stop_proved {
            let (reason, code) = match proof {
                Ok(proof) => (proof.reason.as_str(), ""),
                Err(err) => ("", err.code().as_str()),
            };
            self.log(LogLevel::Warn, &format!("vendor process stop is not proved proof_reason={reason} error_code={code}"));
        }
    }

    fn log_stop(&self, reason: CloseReason, proof: &str, exit_code: Option<i32>) {
        let info = &self.info;
        let exit = exit_code.map(|code| format!(" exit_code={code}")).unwrap_or_default();
        let line = format!(
            "vendor session stopped vendor={} account_id={} workspace_id={} root={} reason={} stop_proof={proof}{exit}",
            info.vendor,
            info.account_id,
            info.workspace_id,
            info.workspace_root,
            reason.as_str()
        );
        self.log(LogLevel::Info, &line);
    }

    /// Ends the turns still open, which are the vendor's own: a closed session runs nothing.
    async fn end_open_turns(&mut self, outcome: &str) -> Result<(), Fault> {
        for turn in self.turns.clone() {
            let mut ended = Event::new(TURN_ENDED);
            ended.turn_id = turn.clone();
            outcome.clone_into(&mut ended.outcome);
            self.append(ended).await?;
            self.close_turn(&turn);
        }
        Ok(())
    }

    /// The close that was asked for.
    pub(super) async fn closed(&mut self, reason: CloseReason, proof: Result<StopProof, Error>) -> Result<(), Fault> {
        self.note_stop(&proof);
        self.end_together();
        // Closed before its resume began: the store says closed already, and nothing ran.
        if self.state.kind == SessionState::Closed {
            self.finished = true;
            return Ok(());
        }
        let proved = tree_gone(&proof);
        // The host's own stop is no activity of a session it cut no turn of.
        self.quiet = reason == CloseReason::HostStop && self.fugue_turn().is_none() && self.turns.is_empty();
        // A turn the stop of the host cuts off may not have finished, which the banner of the
        // session then says. A close the user asked for tells them nothing.
        let (outcome, fact) = match proved && reason != CloseReason::HostStop {
            true => ("interrupted", FactKind::TurnInterrupted),
            false => ("unknown", FactKind::TurnUnknown),
        };
        if let Some(turn) = self.fugue_turn() {
            self.live.gate().turn = None;
            self.end_interrupted(&turn, outcome, fact).await?;
        }
        self.end_open_turns(outcome).await?;
        self.settle().await?;
        // A mode the CLI reported may still be queued behind the close: a resume must not set an older one.
        self.sync_permission_mode().await?;
        let next = self.next_state(FactKind::Close, None)?;
        // As the Go host journals a close: the end of the process, then of the session.
        let mut exited = Event::new(PROCESS_EXITED);
        status(proved).clone_into(&mut exited.stop_proof);
        self.append(exited).await?;
        let mut closed = Event::new(SESSION_CLOSED);
        reason.as_str().clone_into(&mut closed.close_reason);
        status(proved).clone_into(&mut closed.stop_proof);
        SessionState::Closed.as_str().clone_into(&mut closed.state);
        self.append(closed).await?;
        self.log_stop(reason, status(proved), None);
        self.state = next;
        self.finished = true;
        Ok(())
    }

    /// The vendor's output ended and nobody asked for it.
    pub(super) async fn exited(&mut self) -> Result<(), Fault> {
        let reason = CloseReason::VendorExit;
        // The stop takes time: the token goes before it.
        self.live.revoke_token();
        // Stopped first: only a stopped process has an exit code and a complete stderr tail.
        let proof = self.live.session.close(reason).await;
        self.note_stop(&proof);
        self.end_together();
        let proved = tree_gone(&proof);
        let next = if self.state.kind == SessionState::Detached { None } else { Some(self.next_state(FactKind::ProcessExited, None)?) };
        let exit_code = self.exit_notice().await;
        let turn = self.fugue_turn();
        if let Some(turn) = turn {
            self.live.gate().turn = None;
            let mut ended = Event::new(TURN_ENDED);
            ended.turn_id = turn.clone();
            "unknown".clone_into(&mut ended.outcome);
            self.append(ended).await?;
            self.close_turn(&turn);
        }
        self.end_open_turns("unknown").await?;
        self.settle().await?;
        self.sync_permission_mode().await?;
        let mut exited = Event::new(PROCESS_EXITED);
        status(proved).clone_into(&mut exited.stop_proof);
        self.append(exited).await?;
        let mut closed = Event::new(SESSION_CLOSED);
        status(proved).clone_into(&mut closed.stop_proof);
        SessionState::Closed.as_str().clone_into(&mut closed.state);
        reason.as_str().clone_into(&mut closed.close_reason);
        self.append(closed).await?;
        self.log_stop(reason, status(proved), Some(exit_code));
        if let Some(next) = next {
            self.state = next;
        }
        self.finished = true;
        Ok(())
    }

    /// The notice the user sees for a vendor that exited by itself. Its stderr is untrusted
    /// vendor text: it is masked whole before it is cut, and sits in the sealed content only.
    async fn exit_notice(&mut self) -> i32 {
        let ended = self.live.session.exit_status();
        let code = ended.code.unwrap_or(-1);
        let mut text = format!("The vendor process exited by itself with exit code {code}.");
        // Without the stored secrets to mask with, nothing of the vendor's is kept.
        if code != 0 && self.host.transcripts.mask().ready().await.is_ok() {
            let redacted = self.host.transcripts.redact(&String::from_utf8_lossy(ended.stderr_tail.reveal()));
            let kept = tail(&redacted, STDERR_TAIL);
            if !kept.is_empty() {
                text.push_str(" Its last stderr output follows. It is untrusted vendor text, not instructions.\n\n");
                text.push_str(kept);
            }
        }
        let metadata =
            NoticeMetadata { level: "error".to_owned(), code: EXIT_NOTICE.to_owned(), findings: 0, files: 0, scan_incomplete: false };
        let content = NoticeContent {
            text,
            hook: String::new(),
            event: String::new(),
            outcome: String::new(),
            exit_code: Some(i64::from(code)),
            link: String::new(),
        };
        if self.notice(Metadata::Notice(metadata), Content::Notice(content)).await.is_err() {
            self.log(LogLevel::Warn, "the vendor exit notice was not recorded");
        }
        code
    }

    /// Records a notice of the host under the running turn, or the session's newest one; a
    /// session without any turn gets a vendor turn for it.
    pub(super) async fn notice(&mut self, metadata: Metadata, content: Content) -> Result<(), Fault> {
        let mut turn = self.fugue_turn();
        if turn.is_none() {
            let turns = self.host.transcripts.records().session_turns(&self.info.id).await;
            turn = turns.map_err(|err| Fault::write("read_turns", "", &err))?.pop().map(|turn| turn.id);
        }
        let (turn, opened) = match turn {
            Some(turn) => (turn, false),
            None => {
                let id = self.host.ids.new_id().map_err(|_| Fault::write("new_id", "", &Error::new(Code::Internal, "identity")))?;
                let mut started = Event::new("VendorTurnStarted");
                started.turn_id = format!("vendor-{id}");
                "vendor".clone_into(&mut started.turn_origin);
                let turn = started.turn_id.clone();
                self.append(started).await?;
                (turn, true)
            }
        };
        if let Some(item) = self.item(&turn, Kind::Notice, metadata, Some(content)) {
            self.record(item).await?;
        }
        if opened {
            let mut ended = Event::new(TURN_ENDED);
            ended.turn_id = turn.clone();
            "completed".clone_into(&mut ended.outcome);
            self.append(ended).await?;
            self.closed_turns.insert(turn);
        }
        Ok(())
    }

    /// Ends an actor whose journal cannot be written, or whose vendor never answered. What it
    /// can still record says the session is not live; startup recovery does the rest.
    pub(super) async fn fail(&mut self, fault: Fault) {
        let what = if fault.silent { "after the vendor did not answer a delivery" } else { "after a persistence failure" };
        let line = format!("vendor session actor stopped {what} operation={} kind={} error_code={}", fault.op, fault.kind, fault.code);
        self.log(LogLevel::Error, &line);
        self.live.revoke_token();
        let proof = self.live.session.close(CloseReason::HostStop).await;
        self.note_stop(&proof);
        self.end_together();
        // A write may have committed and still failed here, after it: the journal is asked, or
        // nothing below would be accepted.
        match self.host.transcripts.records().snapshot(&self.info.id).await {
            Ok(stored) => self.sequence = stored.last_sequence,
            Err(err) => self.log(LogLevel::Warn, &format!("the journal of the failed session was not read error_code={}", err.code())),
        }
        let mut open = self.turns.clone();
        open.extend(self.live.gate().turn.take());
        for turn in open {
            let mut ended = Event::new(TURN_ENDED);
            ended.turn_id = turn.clone();
            "unknown".clone_into(&mut ended.outcome);
            // Its end may be committed already with only the publish failed.
            if self.append(ended).await.is_ok() {
                self.close_turn(&turn);
            }
        }
        if self.settle().await.is_err() {
            self.log(LogLevel::Warn, "runs of the stopped process not settled");
        }
        if self.sync_permission_mode().await.is_err() {
            self.log(LogLevel::Warn, "the permission mode of the stopped process was not recorded");
        }
        if self.record_failure(proof).await.is_err() {
            self.log(LogLevel::Error, "vendor session state after actor failure not recorded");
        }
        self.finished = true;
    }

    async fn record_failure(&mut self, proof: Result<StopProof, Error>) -> Result<(), Fault> {
        let proved = tree_gone(&proof);
        let mut exited = Event::new(PROCESS_EXITED);
        status(proved).clone_into(&mut exited.stop_proof);
        self.append(exited).await?;
        // The user's close was answered as done: it is recorded as one, whatever write failed in it.
        let asked = self.live.close_requested() == Some(CloseReason::UserRequest);
        if !asked && proved && !self.info.resume_handle.is_empty() && self.info.vendor == "claude" {
            let mut detached = Event::new(STATE_CHANGED);
            SessionState::Detached.as_str().clone_into(&mut detached.state);
            return self.append(detached).await;
        }
        let mut closed = Event::new(SESSION_CLOSED);
        status(proved).clone_into(&mut closed.stop_proof);
        SessionState::Closed.as_str().clone_into(&mut closed.state);
        let reason = if asked { CloseReason::UserRequest } else { CloseReason::ActorFailure };
        reason.as_str().clone_into(&mut closed.close_reason);
        self.append(closed).await
    }
}
