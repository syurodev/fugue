//! What is done of a turn the vendor began by itself (FUG-695) beside the turns of the host: a lock reaches it also
//! while the actor hears of nothing, and a stop that did not reach it, or that failed, is said.

use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;

use fugue_vault::State as VaultState;
use fugue_vendor_contract::{FactKind, SessionState};
use fugue_vendorstore::Event;

use super::actor::{Actor, Fault, TURN_ENDED};

/// Does `work` with `watch` running beside it.
pub(super) async fn beside<T>(watch: impl Future<Output = Infallible>, work: impl Future<Output = T>) -> T {
    tokio::select! {
        biased;
        never = watch => match never {},
        done = work => done,
    }
}

impl Actor {
    /// Stops the vendor's own turn as soon as the vault is seen locked, for the work during which the actor hears
    /// of nothing.
    pub(super) fn stop_own_on_lock(&self) -> impl Future<Output = Infallible> + Send + 'static {
        let (host, live) = (Arc::clone(&self.host), Arc::clone(&self.live));
        let mut vault = host.vault.observe();
        async move {
            loop {
                if host.vault.snapshot().state != VaultState::Unlocked {
                    live.stop_own(host.relay.as_ref());
                }
                if !vault.changed().await {
                    std::future::pending::<()>().await;
                }
            }
        }
    }

    /// The vendor says it runs no such turn, as while a message is being written to it: no stop reached the turn,
    /// so what it and its subagents ask is taken again, and a later stop is sent again.
    pub(super) fn stop_missed(&self, turn: &str) {
        let mut gate = self.live.gate();
        if gate.own_stopped.as_deref() == Some(turn) {
            gate.own_stopped = None;
        }
    }

    /// The stop of the vendor's own turn failed: what it did is unknown, as for a turn of the host's.
    pub(super) async fn end_own_unstopped(&mut self, turn: &str) -> Result<(), Fault> {
        let mut ended = Event::new(TURN_ENDED);
        ended.turn_id = turn.to_owned();
        "unknown".clone_into(&mut ended.outcome);
        // A session that waits for the vault goes on waiting.
        let next = (self.state.kind == SessionState::Ready).then(|| self.next_state(FactKind::Detach, None)).transpose()?;
        if next.is_some() {
            SessionState::Detached.as_str().clone_into(&mut ended.state);
        }
        self.append(ended).await?;
        if let Some(next) = next {
            self.state = next;
        }
        self.close_turn(turn);
        Ok(())
    }
}
