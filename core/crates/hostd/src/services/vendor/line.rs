//! The line in which the controls of a session are sent. A call takes its place as it arrives,
//! so that changes reach the vendor in the order they were asked, and it gives up, with nothing
//! sent, once its caller no longer waits.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::Controls;
use futures::future::{self, BoxFuture};
use futures::FutureExt;
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;

use super::command::ANSWER_LIMIT;
use super::failure::{self, Failed};
use super::live::Live;
use super::VendorSessions;

/// A call's place in line.
pub(super) struct Place {
    /// The run of the session the call was made for.
    live: Option<Arc<Live>>,
    turn: Option<BoxFuture<'static, OwnedMutexGuard<()>>>,
    until: Instant,
}

/// A call whose turn has come. The line is held until it is dropped.
pub(super) struct Admitted {
    pub(super) live: Arc<Live>,
    until: Instant,
    _held: Option<OwnedMutexGuard<()>>,
}

fn too_late() -> Failed {
    Failed::new(Code::DeadlineExceeded, "the vendor session was busy and nothing was sent to the vendor")
}

impl VendorSessions {
    /// To be called before the first await of a call. `ordered` calls are sent one after another;
    /// `limit` is how long the call is waited for.
    pub(super) fn place(&self, session: &str, limit: Duration, ordered: bool) -> Place {
        let live = self.live(session);
        let turn = live.as_ref().filter(|_| ordered).map(|live| {
            // Polled once, which is what queues it; no task budget may put that off.
            let mut waiting = Box::pin(tokio::task::unconstrained(Arc::clone(&live.changes).lock_owned()));
            match (&mut waiting).now_or_never() {
                Some(held) => future::ready(held).boxed(),
                None => waiting.boxed(),
            }
        });
        Place { live, turn, until: Instant::now() + limit.min(ANSWER_LIMIT) }
    }

    /// Waits for the place and then for the actor's consent, no longer than the caller does.
    pub(super) async fn admitted(&self, session: &str, place: Place) -> Result<Admitted, Failed> {
        let Place { live: seen, turn, until } = place;
        let waited = async {
            let held = match turn {
                Some(turn) => Some(turn.await),
                None => None,
            };
            let live = self.controlled(session).await?;
            // A run that started after the call is not the one it was made for.
            if !seen.is_some_and(|seen| Arc::ptr_eq(&seen, &live)) {
                return Err(failure::not_live());
            }
            Ok(Admitted { live, until, _held: held })
        };
        tokio::time::timeout_at(until, waited).await.unwrap_or_else(|_| Err(too_late()))
    }

    /// The vendor's controls for a call that is still waited for: the last check before a send.
    pub(super) fn sending<'a>(&self, admitted: &'a Admitted) -> Result<&'a dyn Controls, Failed> {
        if Instant::now() >= admitted.until {
            return Err(too_late());
        }
        self.controls(&admitted.live)
    }
}
