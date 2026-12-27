//! What a vendor session still holds when it ends or the vault locks: the observations the adapter settled but the
//! actor has not read, and the text of an unfinished answer.

use std::time::Duration;

use fugue_vault::State as VaultState;
use fugue_vendor_contract::Events;
use tokio::time::Instant;

use super::actor::Actor;
use super::failure::{vault_locked, Failed};
use super::live::Signal;

/// The longest a close waits for the events of a process that is stopped. They are there already: the adapter settles
/// them before the close returns.
const DRAIN_LIMIT: Duration = Duration::from_secs(1);

impl Actor {
    /// Stores what the adapter still has to say before a close is recorded, so that nothing it settled is dropped.
    /// Returns whether the events ended. A request is not taken up: nobody can answer it any more.
    pub(super) async fn drain_before(&mut self, signal: &Signal, events: &mut Box<dyn Events>) -> bool {
        if !matches!(signal, Signal::Closed { .. }) {
            return false;
        }
        let deadline = Instant::now() + DRAIN_LIMIT;
        loop {
            self.follow_vault(events);
            // Only the wait is bounded: a write is never cut off in its middle.
            let Ok(next) = tokio::time::timeout_at(deadline, events.next()).await else { return false };
            let Some(mut observation) = next else { return true };
            observation.server_request = None;
            if let Err(fault) = self.observe(observation).await {
                self.fail(fault).await;
                return true;
            }
        }
    }

    pub(super) fn unlocked(&self) -> bool {
        self.host.vault.snapshot().state == VaultState::Unlocked
    }

    /// Refuses to hand anything to the vendor once the vault locked.
    pub(super) fn require_vault(&self) -> Result<(), Failed> {
        if self.unlocked() {
            Ok(())
        } else {
            Err(vault_locked())
        }
    }

    /// Tells the session what the vault did since the last look. A lock drops the text held of unfinished answers, and
    /// so does a skipped revision: the vault locked and opened again while the actor was busy.
    pub(super) fn follow_vault(&mut self, events: &mut Box<dyn Events>) {
        let now = self.host.vault.snapshot();
        if self.vault_seen == Some(now.revision) {
            return;
        }
        let missed = self.vault_seen.is_some_and(|seen| now.revision > seen.saturating_add(1));
        let unlocked = now.state == VaultState::Unlocked;
        if missed || !unlocked {
            self.live.session.hold_text(false);
            events.forget_text();
        }
        if unlocked {
            self.live.session.hold_text(true);
        }
        self.vault_seen = Some(now.revision);
    }
}
