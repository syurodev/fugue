//! Handing one message to the vendor: the checks right before it, the durable claim of its
//! command (FUG-612), the delivery limit and what is recorded once the vendor took it.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_transcript::{Content, Item, Kind, Metadata, UserMessageContent, UserMessageMetadata};
use fugue_vendor_contract::{session_closed, CloseReason, FactKind, Input, InputOrigin, SessionState, TurnRef};
use fugue_vendorstore::{refusal_of, Event, Refusal, Release, VendorStore};
use futures::future::BoxFuture;
use tokio::time::Instant;

use super::actor::{Actor, Fault};
use super::command::{hex, sha256};
use super::failure::{claimed_unknown, command_conflict, public, safe, state_refused, unrecorded, Failed};
use super::live::Live;
use super::own::beside;
use super::sent::Sent;
use crate::config::LogLevel;

/// The sends the host began.
static SENDS: AtomicU64 = AtomicU64::new(0);

/// How long the vendor may take over one delivery. Nothing else ends a call it never answers.
pub(super) const DELIVERY_LIMIT: Duration = Duration::from_secs(120);
/// How long a delivery has to return once its session is closed.
const CLOSE_GRACE: Duration = Duration::from_secs(15);
/// The longest a turn waits for its start snapshot.
pub(super) const SNAPSHOT_CAP: Duration = Duration::from_secs(10);

/// The durable name and meaning of one command: digests only.
#[derive(Clone)]
pub(super) struct Claim {
    pub(super) key: String,
    digest: [u8; 32],
}

impl Claim {
    pub(super) fn new(command_id: &str, digest: [u8; 32]) -> Self {
        let key = hex(&sha256(command_id));
        Self { key, digest }
    }

    /// What the store knows of the command: `false` when it was never handed to a vendor (no
    /// claim, or a released one), `true` when it was delivered and recorded. Anything else is
    /// refused.
    pub(super) async fn delivered(&self, records: &VendorStore, session: &str) -> Result<bool, Failed> {
        let Some(claim) = records.command_claim(&self.key).await.map_err(|err| public(&err))? else { return Ok(false) };
        if claim.session_id != session || claim.digest.reveal().as_slice() != self.digest {
            return Err(command_conflict());
        }
        match (claim.delivered, claim.released) {
            (true, _) => Ok(true),
            (false, true) => Ok(false),
            (false, false) => Err(claimed_unknown()),
        }
    }

    /// Claims the command for the session. The store refuses a locked vault in the same step.
    pub(super) async fn take(&self, records: &VendorStore, session: &str) -> Result<Release, Failed> {
        match records.claim_command(session, &self.key, self.digest.to_vec()).await {
            Ok(release) => Ok(release),
            Err(err) if refusal_of(&err) == Some(Refusal::CommandClaimed) => {
                // Another attempt claimed it since the lookup.
                self.delivered(records, session).await?;
                Err(claimed_unknown())
            }
            Err(err) => Err(public(&err)),
        }
    }
}

/// How the transcript names who wrote `input`.
pub(super) fn origin_of(input: &Input) -> &'static str {
    if input.origin == InputOrigin::Fugue {
        "fugue"
    } else {
        "user"
    }
}

pub(super) fn stopped() -> Failed {
    Failed::new(Code::Canceled, "the message was stopped before it reached the vendor")
}

impl Actor {
    /// Starts a turn. The outer error ends the actor; the inner one only refuses the message.
    pub(super) async fn send(&mut self, input: Input, sent: Sent, claim: Claim) -> Result<Result<(), Failed>, Fault> {
        if self.state.kind != SessionState::Ready {
            return Ok(Err(state_refused()));
        }
        {
            let mut gate = self.live.gate();
            (gate.sending, gate.stop_requested) = (true, false);
            // Of the host, not of this run: a resumed session must not count from the start again.
            gate.sends = SENDS.fetch_add(1, Ordering::Relaxed) + 1;
        }
        // The actor hears of a lock only after this: a turn of the vendor's own is stopped at once.
        let lock = self.stop_own_on_lock();
        // Asked once a Stop finds `sending`, so that one of the two sees it.
        let outcome = match sent.given_up() {
            true => Ok(Err(stopped().untouched())),
            false => beside(lock, Box::pin(self.start_turn(input, sent, claim))).await,
        };
        {
            let mut gate = self.live.gate();
            (gate.sending, gate.stop_requested) = (false, false);
        }
        outcome
    }

    async fn start_turn(&mut self, input: Input, sent: Sent, claim: Claim) -> Result<Result<(), Failed>, Fault> {
        // The baseline precedes the input, so the diff holds only what the turn changed.
        let baseline = self.baseline().await;
        let origin = origin_of(&input);
        // Before the vendor has the message: it may ask for an image before the row is written.
        self.host.transcripts.originals().put(&self.info.id, sent.originals());
        let turn = match self.hand_over(input, &claim).await {
            Ok(Ok(turn)) => turn,
            refused => {
                self.host.transcripts.originals().clear(&self.info.id);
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
            self.host.snapshots.discard(&self.info.id, baseline).await;
            self.live.gate().turn = None;
            self.live.request_close(CloseReason::ActorFailure);
            return Ok(Err(unrecorded()));
        }
        self.track(&turn.id, baseline);
        self.state = next;
        self.log(LogLevel::Info, &format!("vendor turn started turn_id={}", turn.id));
        if !self.record_message(&turn.id, origin, sent).await? {
            return Ok(Err(unrecorded()));
        }
        self.crash_point();
        // Without the mark a retry after a restart answers "unknown", which is still safe.
        if self.host.transcripts.records().command_delivered(&self.info.id, &claim.key).await.is_err() {
            self.log(LogLevel::Warn, "a delivered vendor command was not marked");
        }
        self.sync_permission_mode().await.map_err(Fault::handed)?;
        Ok(Ok(()))
    }

    /// Stores the message the vendor took as a row of `turn`; `false` when the item could get no
    /// identity.
    pub(super) async fn record_message(&mut self, turn: &str, origin: &str, sent: Sent) -> Result<bool, Fault> {
        let content = self.keep(sent).await;
        let Some(item) = self.user_message(turn, origin, content, "") else { return Ok(false) };
        self.sent_row = Some((turn.to_owned(), item.id.clone()));
        self.record(item).await.map_err(Fault::handed)?;
        Ok(true)
    }

    /// A message of the person, of the lead or of Fugue as an item of `turn`.
    pub(super) fn user_message(&self, turn: &str, origin: &str, content: UserMessageContent, status: &str) -> Option<Item> {
        let metadata = Metadata::UserMessage(UserMessageMetadata { origin: origin.to_owned(), status: status.to_owned() });
        self.item(turn, Kind::UserMessage, metadata, Some(Content::UserMessage(content)))
    }

    /// Gives back the claim of a command whose message never reached the vendor.
    pub(super) async fn release(&self, release: Release) {
        if self.host.transcripts.records().release_command(release).await.is_err() {
            // A retry is then answered "unknown", which sends nothing.
            self.log(LogLevel::Warn, "a held back vendor command was not released");
        }
    }

    /// Takes the start snapshot within its cap and logs how long it took. A stop or a close ends
    /// the wait: the message is then not sent, so nothing needs its start.
    pub(super) async fn baseline(&self) -> Option<String> {
        let started = Instant::now();
        let begin = tokio::time::timeout(SNAPSHOT_CAP, self.host.snapshots.begin(&self.info.id, &self.cwd));
        let taken = tokio::select! {
            biased;
            () = self.live.send_given_up() => None,
            taken = begin => Some(taken),
        };
        let timed_out = matches!(taken, Some(Err(_)));
        let line = format!("vendor turn start snapshot elapsed_ms={} timed_out={timed_out}", started.elapsed().as_millis());
        self.log(LogLevel::Info, &line);
        taken.and_then(Result::ok).flatten()
    }

    /// The last checks, then the vendor. A stop or a lock seen here keeps the message back.
    async fn hand_over(&mut self, input: Input, claim: &Claim) -> Result<Result<TurnRef, Failed>, Fault> {
        if self.live.gate().stop_requested {
            return Ok(Err(stopped()));
        }
        // Claimed before the vendor sees it: a crash from here on answers a retry "unknown".
        let release = match claim.take(self.host.transcripts.records(), &self.info.id).await {
            Ok(release) => release,
            Err(refused) => return Ok(Err(refused)),
        };
        // Asked again: the vault may have locked, or the user stopped or closed the session,
        // while the claim was written. Nothing has reached the vendor, so the command is released.
        let held = match self.require_vault() {
            Err(locked) => Some(locked),
            Ok(()) if self.live.close_requested().is_some() => Some(public(&session_closed())),
            Ok(()) => self.live.gate().stop_requested.then(stopped),
        };
        if let Some(held) = held {
            self.release(release).await;
            return Ok(Err(held));
        }
        // Before the vendor has it, so that no call it makes in answer comes first.
        if input.origin == InputOrigin::User {
            self.live.user_spoke();
        }
        let session = Arc::clone(&self.live.session);
        let sent = within_limit(&self.live, session.send(input)).await?;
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

/// Runs one delivery under the limit. Past it the run loses its token and the session is closed,
/// which is what ends a call the vendor never answers.
pub(super) async fn within_limit<T>(live: &Live, delivery: BoxFuture<'_, Result<T, Error>>) -> Result<Result<T, Error>, Fault> {
    let mut delivery = delivery;
    if let Ok(sent) = tokio::time::timeout(DELIVERY_LIMIT, &mut delivery).await {
        return Ok(sent);
    }
    live.revoke_token();
    let (_, late) = tokio::join!(live.session.close(CloseReason::ActorFailure), tokio::time::timeout(CLOSE_GRACE, &mut delivery));
    match late {
        Ok(Ok(sent)) => Ok(Ok(sent)),
        _ => Err(Fault::silent()),
    }
}
