//! What the server tells its owner about connections, and the rate limit on refusal reports.

use std::time::Duration;

use futures::future::BoxFuture;
use tokio::time::Instant;

use crate::peer::ConnectionId;

/// Least time between two reports of the same [`Refusal`].
const REFUSAL_REPORT_PERIOD: Duration = Duration::from_secs(10);

/// Why a connection was not served. Carries nothing about the peer, so it is safe to log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// [`crate::MAX_CONNECTIONS`] are already being served.
    ConnectionCap,
    /// The peer runs as another user, or its credentials could not be read.
    PeerUid,
    /// The listener failed to accept, for example out of descriptors.
    Accept,
}

/// The owner of the connections a [`crate::BoundUnixServer`] serves.
pub trait ConnectionHooks: Send + Sync + 'static {
    /// A connection passed the peer check and is about to be served.
    fn accepted(&self, _id: ConnectionId) {}

    /// Whether the connection holds a lease. One that holds none when the handshake timeout
    /// expires is closed, whatever it has sent; the default keeps none.
    fn is_leased(&self, _id: ConnectionId) -> bool {
        false
    }

    /// Resolves once the owner no longer wants the connection served, lease or not: it is told to
    /// go away, and dropped a moment later whatever it still has. Asked once, after
    /// [`Self::accepted`] and before anything is served; the default never resolves.
    fn ended(&self, _id: ConnectionId) -> BoxFuture<'static, ()> {
        Box::pin(std::future::pending())
    }

    /// The connection is gone, however it ended. Its request handlers may still be running.
    fn closed(&self, _id: ConnectionId) {}

    /// `count` connections were refused since the last report of this reason.
    fn refused(&self, _reason: Refusal, _count: u64) {}
}

/// Counts refusals and reports each reason at most once per period, so a peer that keeps dialing
/// cannot flood the owner's log.
#[derive(Default)]
pub(crate) struct Refusals {
    last: [Option<Instant>; 3],
    pending: [u64; 3],
}

impl Refusals {
    pub(crate) fn record(&mut self, reason: Refusal, now: Instant, hooks: &dyn ConnectionHooks) {
        let slot = reason as usize;
        self.pending[slot] += 1;
        if self.last[slot].is_none_or(|last| now.duration_since(last) >= REFUSAL_REPORT_PERIOD) {
            self.last[slot] = Some(now);
            hooks.refused(reason, std::mem::take(&mut self.pending[slot]));
        }
    }

    /// Reports what is still unreported, at shutdown.
    pub(crate) fn flush(&mut self, hooks: &dyn ConnectionHooks) {
        for reason in [Refusal::ConnectionCap, Refusal::PeerUid, Refusal::Accept] {
            let count = std::mem::take(&mut self.pending[reason as usize]);
            if count > 0 {
                hooks.refused(reason, count);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Seen(Mutex<Vec<(Refusal, u64)>>);

    impl ConnectionHooks for Seen {
        fn refused(&self, reason: Refusal, count: u64) {
            self.0.lock().unwrap().push((reason, count));
        }
    }

    #[test]
    fn refusals_are_reported_once_per_period_with_their_count() {
        let (seen, mut refusals, start) = (Seen::default(), Refusals::default(), Instant::now());
        for millis in [0, 1, 2] {
            refusals.record(Refusal::PeerUid, start + Duration::from_millis(millis), &seen);
        }
        refusals.record(Refusal::Accept, start, &seen);
        refusals.record(Refusal::PeerUid, start + REFUSAL_REPORT_PERIOD, &seen);
        refusals.record(Refusal::PeerUid, start + REFUSAL_REPORT_PERIOD, &seen);
        refusals.flush(&seen);
        let want = [(Refusal::PeerUid, 1), (Refusal::Accept, 1), (Refusal::PeerUid, 3), (Refusal::PeerUid, 1)];
        assert_eq!(*seen.0.lock().unwrap(), want);
    }
}
