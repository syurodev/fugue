//! The confirmation of one call of Fugue's own tools: the card, the wait for its end and the
//! one-use receipt of an approval. Only a client answers (`rpc`). Whoever stops waiting takes the
//! card with it, and whatever of its answer was not used; so does a change of the configuration of
//! its workspace.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_interaction::{Binding, Kind, Outcome, Owner, Spec};
use fugue_platform::errcode::Error;

use super::Approvals;

/// How a confirmation ended.
pub(crate) enum Answer {
    /// The user allowed it and the approval of this very call is used up.
    Allowed,
    /// The user denied it, with the words they gave; often none.
    Denied(String),
    /// Ended by a lock, a stop or a change of the workspace's configuration.
    Withdrawn,
    /// Nobody answered in time.
    Expired,
    /// The approval could not be claimed for this call.
    Unusable,
}

/// The cards that wait or were not claimed yet: the workspace and the operation of each.
#[derive(Default)]
pub(super) struct NativeCards(Mutex<Vec<(String, String)>>);

impl NativeCards {
    fn entries(&self) -> MutexGuard<'_, Vec<(String, String)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ends every card of the workspace.
    pub(super) fn end(&self, owner: &Owner, workspace_id: &str) {
        for (_, operation) in self.entries().iter().filter(|(workspace, _)| workspace == workspace_id) {
            owner.invalidate_operation(operation);
        }
    }
}

/// Ends the request of `operation` when dropped. After a claim there is none left.
struct Withdrawn<'a> {
    owner: &'a Owner,
    cards: &'a NativeCards,
    operation: String,
}

impl Drop for Withdrawn<'_> {
    fn drop(&mut self) {
        self.cards.entries().retain(|(_, operation)| *operation != self.operation);
        self.owner.invalidate_operation(&self.operation);
    }
}

impl Approvals {
    /// Whether a session grant covers the call of `binding`.
    pub(crate) fn granted(&self, binding: &Binding) -> bool {
        self.owner.has_grant(binding)
    }

    /// Asks the user what `spec` says, for at most `lifetime`, and claims the approval for the
    /// binding of the request. `spec` must name an operation of its own.
    pub(crate) async fn confirm(&self, mut spec: Spec, lifetime: Duration) -> Result<Answer, Error> {
        spec.expires_at = Some(self.clock.now() + lifetime);
        let binding = spec.binding.clone();
        let operation = spec.operation_id.clone();
        let (ticket, _) = {
            // Held over both, so that a change of the configuration never misses a new card.
            let mut cards = self.native.entries();
            let made = self.owner.ensure(spec)?;
            cards.push((binding.workspace_id.clone(), operation.clone()));
            made
        };
        let _withdrawn = Withdrawn { owner: &self.owner, cards: &self.native, operation };
        let id = ticket.request_id;
        // Registered before it is looked at, so that no end is missed.
        let ended = self.waiters.register(&id);
        if self.owner.lookup(&id).is_some_and(|ticket| ticket.resolution.is_none()) {
            let _ = ended.await;
        }
        self.waiters.end(&id);
        let Some(end) = self.owner.lookup(&id).and_then(|ticket| ticket.resolution) else { return Ok(Answer::Withdrawn) };
        Ok(match end.outcome {
            Outcome::AllowedOnce | Outcome::AllowedSession => match self.owner.claim_receipt(&end.receipt_id, Kind::Confirm, &binding) {
                Ok(_) => Answer::Allowed,
                Err(_) => Answer::Unusable,
            },
            Outcome::Expired => Answer::Expired,
            Outcome::Denied => Answer::Denied(end.text),
            _ => Answer::Withdrawn,
        })
    }
}
