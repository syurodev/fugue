//! The stop of a host the app started, once no client is left (`serve --app-idle-grace`).
//!
//! As the Go host: a client is a connection whose `Hello` was accepted, of any kind. The grace
//! runs while there is none, from the start of the host and from the release of the last lease; a
//! lease taken meanwhile ends it, and the next release starts a whole one. Running turns,
//! pending approvals and sessions nobody watches do not keep the host: its stop ends them. It
//! waits on the leases and on one timer, so an idle host does not wake.

use std::sync::Arc;
use std::time::Duration;

use crate::state::HostState;

pub(crate) const APP_IDLE_GRACE: Duration = Duration::from_secs(10);

/// Returns once the host drains; true when the grace is what started the drain.
pub(crate) async fn stop_when_unused(state: Arc<HostState>, grace: Duration) -> bool {
    let mut leases = state.leases();
    loop {
        if leases.wait_for(|held| *held == 0).await.is_err() {
            return false;
        }
        tokio::select! {
            changed = leases.changed() => if changed.is_err() { return false },
            () = tokio::time::sleep(grace) => {
                let first = !state.is_draining();
                if state.stop_if_unused() {
                    return first;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "tests/idle.rs"]
mod tests;
