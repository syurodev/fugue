//! The stop of a host the app started, once no client is left (`serve --app-idle-grace`).
//!
//! As the Go host: a client is a connection whose `Hello` was accepted, of any kind. The grace
//! runs while there is none, from the start of the host and from the release of the last lease; a
//! lease taken meanwhile ends it, and the next release starts a whole one. Running turns,
//! pending approvals and sessions nobody watches do not keep the host: its stop ends them.
//!
//! After the grace the stop waits for the end snapshot of a turn that is over and for a clean-up
//! of the snapshots, which it would cut. It waits on the leases, that count and one timer, so an
//! idle host does not wake.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::state::HostState;

pub(crate) const APP_IDLE_GRACE: Duration = Duration::from_secs(10);
/// How long at most the stop waits for work it would cut: a guard against a host that never
/// stops, such as one on a mount that does not answer. A later clean-up finishes what is cut.
const AT_WORK_LIMIT: Duration = Duration::from_secs(5 * 60);

/// Returns once the host drains; true when the grace is what started the drain.
pub(crate) async fn stop_when_unused(state: Arc<HostState>, grace: Duration, mut at_work: watch::Receiver<usize>) -> bool {
    let mut leases = state.leases();
    loop {
        if leases.wait_for(|held| *held == 0).await.is_err() {
            return false;
        }
        tokio::select! {
            changed = leases.changed() => if changed.is_err() { return false },
            () = unused_for(grace, &mut at_work) => {
                let first = !state.is_draining();
                // A client may have come and gone since the grace began, with this not told yet.
                if state.stop_if_unused(&leases) {
                    return first;
                }
            }
        }
    }
}

/// The grace, and then the end of the work a stop would cut.
async fn unused_for(grace: Duration, at_work: &mut watch::Receiver<usize>) {
    tokio::time::sleep(grace).await;
    // A channel that closed, or the limit: the stop goes on.
    let _ = tokio::time::timeout(AT_WORK_LIMIT, at_work.wait_for(|count| *count == 0)).await;
}

#[cfg(test)]
#[path = "tests/idle.rs"]
mod tests;
