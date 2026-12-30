//! A message into the running turn, and the host's prompt queue. A steer goes the way of a send:
//! the vault is asked right before, its command is claimed before the vendor sees it, and it
//! reaches the turn the user saw or none.
//!
//! The queue holds prompts for a vendor that cannot steer. Every served vendor steers, so no
//! prompt is ever held: the two calls answer as the Go host does for such a session.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{session_closed, turn_not_running, Input, InputOrigin, SessionState, TurnRef};

use super::actor::{Actor, Fault};
use super::command::ANSWER_LIMIT;
use super::deliver::{self, within_limit, Claim};
use super::failure::{self, public, safe, turn_not_active, Failed};
use super::live::{Command, Seen};
use super::ops::{prepare, still_running, Done, Message, Prepared, INPUT_LIMIT, RESUMABLE_BY_SEND};
use super::sent::Sent;
use super::start::stopped;
use super::VendorSessions;
use crate::config::LogLevel;

const ALREADY_SENT: &str = "That message was already sent.";
const NONE_QUEUED: &str = "No messages were queued.";

impl VendorSessions {
    pub(super) async fn steer_command(self: &Arc<Self>, command_id: &str, message: Message) -> Result<(), Failed> {
        let Prepared { session_id, input, sent, claim, canonical } = prepare("steer", command_id, message)?;
        let canonical: Vec<&str> = canonical.iter().map(String::as_str).collect();
        // Taken as the call arrives: a turn that starts later is not the one the user saw.
        let seen = self.live(&session_id).map_or(Seen::Nothing, |live| live.seen_turn());
        let (service, id) = (Arc::clone(self), session_id);
        let work = async move { service.deliver_steer(&id, input, sent, claim, seen).await.map(|()| Done::Nothing) };
        let done = self.commands.run(command_id, &canonical, INPUT_LIMIT, work).await?;
        done.map(drop).ok_or_else(still_running)
    }

    async fn deliver_steer(&self, session: &str, mut input: Input, mut sent: Sent, claim: Claim, seen: Seen) -> Result<(), Failed> {
        if !self.unlocked() {
            return Err(failure::vault_locked());
        }
        let records = self.transcripts.records();
        // Also after the memory of the command is gone, and after a restart.
        if claim.delivered(records, session).await? {
            return Ok(());
        }
        self.account_still_served(session).await?;
        self.check_input(&input)?;
        let _preparing = self.fit_input(session, &mut input, &mut sent).await?;
        let outcome = match self.live(session) {
            Some(live) => {
                let asked = claim.clone();
                match live.call(|reply| Command::Steer { input, sent, claim, seen, reply }).await {
                    Some(sent) => sent,
                    // As a send: the claim says whether the vendor may have the message.
                    None => asked.delivered(records, session).await.and_then(|known| if known { Ok(()) } else { Err(failure::not_live()) }),
                }
            }
            None => Err(failure::not_live()),
        };
        match outcome {
            Err(failed) if failed.code == Code::VendorSessionNotFound => match records.snapshot(session).await {
                Ok(info) if stopped(&info.state) => Err(Failed::new(Code::VendorSessionState, RESUMABLE_BY_SEND)),
                _ => Err(failed),
            },
            outcome => outcome,
        }
    }

    /// Only a session of a vendor that cannot steer holds prompts.
    pub(super) async fn queue_command(&self, message: Message) -> Result<(), Failed> {
        let Prepared { session_id, .. } = prepare("queue", "", message)?;
        self.capable(&session_id, |caps| !caps.steer).await?;
        Err(Failed::new(Code::VendorUnsupported, "the prompt queue is not served yet"))
    }

    pub(super) async fn cancel_queued_prompts(
        self: &Arc<Self>,
        command_id: &str,
        session: &str,
        prompt: &str,
    ) -> Result<(i32, &'static str), Failed> {
        self.transcripts.records().snapshot(session).await.map_err(|err| public(&err))?;
        let message = if prompt.is_empty() { NONE_QUEUED } else { ALREADY_SENT };
        let work = async move { Ok(Done::Cancelled(0, message)) };
        match self.commands.run(command_id, &["cancel_queued_prompts", session, prompt], ANSWER_LIMIT, work).await? {
            Some(Done::Cancelled(count, message)) => Ok((count, message)),
            _ => Err(still_running()),
        }
    }
}

impl Actor {
    /// Sends into the running turn. The outer error ends the actor; the inner one only refuses
    /// the message.
    pub(super) async fn steer(&mut self, input: Input, sent: Sent, claim: Claim, seen: Seen) -> Result<Result<(), Failed>, Fault> {
        if self.state.kind != SessionState::Running {
            return Ok(Err(turn_not_active()));
        }
        let Some(turn) = self.fugue_turn() else { return Ok(Err(turn_not_active())) };
        // A steer is enqueued after its images are scaled, and other sends may have gone by: a turn
        // that was starting is the one running now only if no send began since.
        let sends = self.live.gate().sends;
        let same = match seen {
            Seen::Turn(saw) => saw == turn,
            Seen::Starting(send) => send == sends,
            Seen::Nothing => false,
        };
        if !same {
            return Ok(Err(turn_not_active()));
        }
        if let Some(held) = self.held_back(&turn) {
            return Ok(Err(held));
        }
        if self.waits_for_too_many() {
            return Ok(Err(Failed::user(Code::VendorSessionState, failure::TOO_MANY_WAITING)));
        }
        let records = self.host.transcripts.records();
        let release = match claim.take(records, &self.info.id).await {
            Ok(release) => release,
            Err(refused) => return Ok(Err(refused)),
        };
        // Asked again, as for a send: what changed while the claim was written keeps it back.
        if let Some(held) = self.held_back(&turn) {
            self.release(release).await;
            return Ok(Err(held));
        }
        // A message into a running turn is one of the user's too.
        if input.origin == InputOrigin::User {
            self.live.user_spoke();
        }
        // As for a send: held until the turn ends.
        let held = self.host.transcripts.originals().put(&self.info.id, sent.originals());
        let session = Arc::clone(&self.live.session);
        let id = TurnRef { id: turn };
        let origin = deliver::origin_of(&input);
        let token = match within_limit(&self.live, session.steer(&id, input)).await? {
            Ok(token) => token,
            Err(err) => {
                self.log(LogLevel::Warn, &format!("vendor steer failed error_code={}", err.code()));
                // A refused message has no row to answer for its images, and they take room of the turn's.
                self.host.transcripts.originals().remove(&self.info.id, &held);
                let told = err.to_string();
                // The two refusals that say nothing was written.
                if told == turn_not_running().to_string() {
                    self.release(release).await;
                    return Ok(Err(turn_not_active()));
                }
                if told == session_closed().to_string() {
                    self.release(release).await;
                    return Ok(Err(public(&err)));
                }
                return Ok(Err(public(&safe(&err))));
            }
        };
        // Only now that the vendor was handed it. The CLI's own echo of it makes no row, so this is
        // its one row.
        if !self.hold_message(&id.id, origin, sent, token).await? {
            return Ok(Err(failure::unrecorded()));
        }
        if self.host.transcripts.records().command_delivered(&self.info.id, &claim.key).await.is_err() {
            self.log(LogLevel::Warn, "a delivered vendor command was not marked");
        }
        Ok(Ok(()))
    }

    /// Why nothing may be sent into `turn` now.
    fn held_back(&self, turn: &str) -> Option<Failed> {
        if let Err(locked) = self.require_vault() {
            return Some(locked);
        }
        if self.live.close_requested().is_some() {
            return Some(public(&session_closed()));
        }
        let gate = self.live.gate();
        let stopping = gate.interrupted.as_deref() == Some(turn) || gate.withdrawn.iter().any(|marked| marked == turn);
        stopping.then(deliver::stopped)
    }
}
