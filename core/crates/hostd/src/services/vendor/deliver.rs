//! Handing one message to the vendor: the checks right before it, the durable claim of its
//! command (FUG-612), the delivery limit and what is recorded once the vendor took it.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_transcript::{Content, Kind, Metadata, UserMessageContent, UserMessageMetadata};
use fugue_vendor_contract::{session_closed, CloseReason, FactKind, Input, InputOrigin, SessionState, TurnRef};
use fugue_vendorstore::{refusal_of, Event, Refusal, VendorStore};
use tokio::time::Instant;

use super::actor::{Actor, Fault};
use super::command::sha256;
use super::failure::{claimed_unknown, command_conflict, public, safe, state_refused, Failed};
use crate::config::LogLevel;

/// How long the vendor may take over one delivery. Nothing else ends a call it never answers.
pub(super) const DELIVERY_LIMIT: Duration = Duration::from_secs(120);
/// How long a delivery has to return once its session is closed.
const CLOSE_GRACE: Duration = Duration::from_secs(15);
/// The longest a turn waits for its start snapshot.
pub(super) const SNAPSHOT_CAP: Duration = Duration::from_secs(10);

/// The durable name and meaning of one command: digests only.
#[derive(Clone)]
pub(super) struct Claim {
    key: String,
    digest: [u8; 32],
}

impl Claim {
    pub(super) fn new(command_id: &str, digest: [u8; 32]) -> Self {
        let key = sha256(command_id).iter().map(|byte| format!("{byte:02x}")).collect();
        Self { key, digest }
    }

    /// What the store knows of the command: `false` when it was never handed to a vendor, `true`
    /// when it was delivered and recorded. Anything else is refused.
    pub(super) async fn delivered(&self, records: &VendorStore, session: &str) -> Result<bool, Failed> {
        let Some(claim) = records.command_claim(&self.key).await.map_err(|err| public(&err))? else { return Ok(false) };
        if claim.session_id != session || claim.digest.reveal().as_slice() != self.digest {
            return Err(command_conflict());
        }
        if claim.delivered {
            Ok(true)
        } else {
            Err(claimed_unknown())
        }
    }

    async fn take(&self, records: &VendorStore, session: &str) -> Result<(), Failed> {
        match records.claim_command(session, &self.key, self.digest.to_vec()).await {
            Ok(()) => Ok(()),
            Err(err) if refusal_of(&err) == Some(Refusal::CommandClaimed) => {
                // Another attempt claimed it since the lookup.
                self.delivered(records, session).await?;
                Err(claimed_unknown())
            }
            Err(err) => Err(public(&err)),
        }
    }
}

fn stopped() -> Failed {
    Failed::new(Code::Canceled, "the message was stopped before it reached the vendor")
}

impl Actor {
    /// Starts a turn. The outer error ends the actor; the inner one only refuses the message.
    pub(super) async fn send(&mut self, input: Input, claim: Claim) -> Result<Result<(), Failed>, Fault> {
        if self.state.kind != SessionState::Ready {
            return Ok(Err(state_refused()));
        }
        {
            let mut gate = self.live.gate();
            (gate.sending, gate.handed_over, gate.stop_requested) = (true, false, false);
        }
        let outcome = self.start_turn(input, claim).await;
        {
            let mut gate = self.live.gate();
            (gate.sending, gate.handed_over, gate.stop_requested) = (false, false, false);
        }
        outcome
    }

    async fn start_turn(&mut self, input: Input, claim: Claim) -> Result<Result<(), Failed>, Fault> {
        // The baseline precedes the input, so the diff holds only what the turn changed.
        let baseline = self.baseline().await;
        let origin = if input.origin == InputOrigin::Fugue { "fugue" } else { "user" };
        let text = input.text.clone();
        let turn = match self.hand_over(input, &claim).await {
            Ok(Ok(turn)) => turn,
            refused => {
                self.host.snapshots.discard(&self.info.id, baseline).await;
                return refused.map(|turn| turn.map(drop));
            }
        };
        // A stop that came before the vendor knew the turn is sent now.
        let stop = {
            let mut gate = self.live.gate();
            gate.turn = Some(turn.id.clone());
            let stop = std::mem::take(&mut gate.stop_requested);
            if stop {
                gate.interrupted = Some(turn.id.clone());
            }
            stop
        };
        if stop {
            self.live.stop_turn(turn.id.clone());
        }
        let next = self.next_state(FactKind::FugueSend, None)?;
        let mut started = Event::new("VendorTurnStarted");
        started.turn_id = turn.id.clone();
        "fugue".clone_into(&mut started.turn_origin);
        next.kind.as_str().clone_into(&mut started.state);
        if self.append(started).await.is_err() {
            self.live.gate().turn = None;
            self.live.request_close(CloseReason::ActorFailure);
            return Ok(Err(Failed::new(Code::Unavailable, "vendor turn could not be persisted; session is closing")));
        }
        self.track(&turn.id, baseline);
        self.state = next;
        self.log(LogLevel::Info, &format!("vendor turn started turn_id={}", turn.id));
        let metadata = Metadata::UserMessage(UserMessageMetadata { origin: origin.to_owned() });
        let content = Content::UserMessage(UserMessageContent { text, attachments: Vec::new() });
        let Some(item) = self.item(&turn.id, Kind::UserMessage, metadata, Some(content)) else {
            return Ok(Err(Failed::new(Code::Internal, "could not allocate transcript item identity")));
        };
        self.record(item).await?;
        self.crash_point();
        // Without the mark a retry after a restart answers "unknown", which is still safe.
        if self.host.transcripts.records().command_delivered(&self.info.id, &claim.key).await.is_err() {
            self.log(LogLevel::Warn, "a delivered vendor command was not marked");
        }
        self.sync_permission_mode().await?;
        Ok(Ok(()))
    }

    /// Takes the start snapshot within its cap and logs how long it took.
    pub(super) async fn baseline(&self) -> Option<String> {
        let started = Instant::now();
        let taken = tokio::time::timeout(SNAPSHOT_CAP, self.host.snapshots.begin(&self.info.id, &self.cwd)).await;
        let line = format!("vendor turn start snapshot elapsed_ms={} timed_out={}", started.elapsed().as_millis(), taken.is_err());
        self.log(LogLevel::Info, &line);
        taken.ok().flatten()
    }

    /// The last checks, then the vendor. A stop or a lock seen here keeps the message back.
    async fn hand_over(&mut self, input: Input, claim: &Claim) -> Result<Result<TurnRef, Failed>, Fault> {
        if self.live.gate().stop_requested {
            return Ok(Err(stopped()));
        }
        if let Err(locked) = self.require_vault() {
            return Ok(Err(locked));
        }
        // Claimed before the vendor sees it: a crash from here on answers a retry "unknown".
        if let Err(refused) = claim.take(self.host.transcripts.records(), &self.info.id).await {
            return Ok(Err(refused));
        }
        if let Err(locked) = self.require_vault() {
            return Ok(Err(locked));
        }
        {
            let mut gate = self.live.gate();
            if gate.stop_requested {
                return Ok(Err(stopped()));
            }
            gate.handed_over = true;
        }
        let session = Arc::clone(&self.live.session);
        let sending = session.send(input);
        tokio::pin!(sending);
        let sent = match tokio::time::timeout(DELIVERY_LIMIT, &mut sending).await {
            Ok(sent) => sent,
            Err(_) => {
                // Closing is what ends a call the vendor never answers.
                let (_, late) = tokio::join!(session.close(CloseReason::ActorFailure), tokio::time::timeout(CLOSE_GRACE, &mut sending));
                match late {
                    Ok(Ok(turn)) => Ok(turn),
                    _ => return Err(Fault::silent()),
                }
            }
        };
        Ok(sent.map_err(|err| {
            self.log(LogLevel::Warn, &format!("vendor turn send failed error_code={}", err.code()));
            // A closed session took nothing.
            if err.to_string() == session_closed().to_string() {
                public(&err)
            } else {
                public(&safe(&err))
            }
        }))
    }
}
