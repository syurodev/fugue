//! A session that cannot go on: its journal cannot be written, or its vendor never answered. The port
//! of `vendor_actor_failure.go`.

use fugue_platform::errcode::Error;
use fugue_process::StopProof;
use fugue_vendor_contract::{CloseReason, SessionState};
use fugue_vendorstore::Event;

use super::actor::{Actor, Fault, SESSION_CLOSED, STATE_CHANGED, TURN_ENDED};
use super::finish::{status, tree_gone, PROCESS_EXITED};
use crate::config::LogLevel;

impl Actor {
    /// Ends an actor whose journal cannot be written, or whose vendor never answered. What it
    /// can still record says the session is not live; startup recovery does the rest.
    pub(super) async fn fail(&mut self, fault: Fault) {
        let what = if fault.silent { "after the vendor did not answer a delivery" } else { "after a persistence failure" };
        let line = format!("vendor session actor stopped {what} operation={} kind={} error_code={}", fault.op, fault.kind, fault.code);
        self.log(LogLevel::Error, &line);
        self.live.revoke_token();
        // What failed is the session's, also inside the host's own stop, which was writing quietly.
        self.quiet = false;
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
