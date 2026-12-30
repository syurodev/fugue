//! What ends a wait on a run: a Stop, a close, the host stopping or a vault lock.

use std::future::Future;
use std::sync::atomic::Ordering;

use fugue_vault::State as VaultState;

use super::Live;
use crate::services::vendor::VendorSessions;

impl Live {
    /// Ends once `holds` is true, which is asked again at every stop and close.
    async fn until(&self, holds: impl Fn(&Self) -> bool) {
        loop {
            let told = self.cut.notified();
            tokio::pin!(told);
            // Listening before it asks, so that nothing is told between the two.
            told.as_mut().enable();
            if holds(self) {
                return;
            }
            told.await;
        }
    }

    /// Ends once the message being prepared will not be sent: a stop or a close.
    pub(in crate::services::vendor) async fn send_given_up(&self) {
        self.until(|live| live.gate().stop_requested || live.close_requested().is_some()).await;
    }

    /// Ends once `turn` is stopped or the run closes: what is being made for that turn has no one
    /// to go to.
    pub(in crate::services::vendor) async fn turn_given_up(&self, turn: &str) {
        self.until(|live| {
            let gate = live.gate();
            let named = |marked: &Option<String>| marked.as_deref() == Some(turn);
            named(&gate.interrupted)
                || named(&gate.own_stopped)
                || gate.withdrawn.iter().any(|marked| marked == turn)
                || live.close_requested().is_some()
        })
        .await;
    }

    /// Ends once the host is stopping.
    pub(in crate::services::vendor) async fn host_stops(&self) {
        self.until(|live| live.host_stop.load(Ordering::Acquire)).await;
    }
}

impl VendorSessions {
    /// Ends once an answer made for `turn` of `session` is no longer wanted, with why.
    pub(crate) fn view_given_up(&self, session: &str, turn: String) -> impl Future<Output = &'static str> + Send + 'static {
        let (vault, live) = (self.vault.clone(), self.live(session));
        let mut locks = vault.observe();
        async move {
            let locked = async { while vault.snapshot().state == VaultState::Unlocked && locks.changed().await {} };
            let stopped = async {
                match &live {
                    Some(live) => live.turn_given_up(&turn).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = locked => "the vault is locked",
                () = stopped => "the turn was stopped",
            }
        }
    }
}
