//! The lines in which the changes of a session are sent. A call takes its place as it arrives,
//! so that changes reach the vendor in the order they were asked, and it gives up, with nothing
//! sent, before its caller stops waiting.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::Controls;
use futures::future::{self, BoxFuture};
use futures::FutureExt;
use tokio::sync::{Mutex, OwnedMutexGuard};
use tokio::time::Instant;

use super::command::ANSWER_LIMIT;
use super::failure::{self, Failed};
use super::live::Live;
use super::VendorSessions;

/// How long before the answer limit a call gives up its place, so that the caller is told that
/// nothing was sent and not that the change is still running.
const MARGIN: Duration = Duration::from_secs(1);

/// What a call changes. The changes of one line are sent one after another.
#[derive(Clone, Copy)]
pub(super) enum Line {
    /// The permission mode is the security setting: nothing else may keep a change of it waiting.
    Mode,
    /// The model and the effort, which a model switch may reset.
    Model,
    /// The MCP servers, which may take long to answer.
    Servers,
}

/// The lines of one run of a session. Each is held from the request to its record, so that the
/// record follows the order the vendor got them in.
#[derive(Default)]
pub(super) struct Lines {
    mode: Arc<Mutex<()>>,
    model: Arc<Mutex<()>>,
    servers: Arc<Mutex<()>>,
}

impl Lines {
    pub(super) fn of(&self, line: Line) -> Arc<Mutex<()>> {
        Arc::clone(match line {
            Line::Mode => &self.mode,
            Line::Model => &self.model,
            Line::Servers => &self.servers,
        })
    }
}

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
    Failed::unsent(Code::VendorSessionState, failure::NOTHING_SENT)
}

impl Place {
    /// Whether the session ran when the call arrived.
    pub(super) fn is_live(&self) -> bool {
        self.live.is_some()
    }
}

impl VendorSessions {
    /// To be called before the first await of a call. A call with a `line` waits for the ones
    /// before it there; `limit` is how long the call is waited for.
    pub(super) fn place(&self, session: &str, limit: Duration, line: Option<Line>) -> Place {
        let live = self.live(session);
        let turn = live.as_ref().zip(line).map(|(live, line)| {
            // Polled once, which is what queues it; no task budget may put that off.
            let mut waiting = Box::pin(tokio::task::unconstrained(live.lines.of(line).lock_owned()));
            match (&mut waiting).now_or_never() {
                Some(held) => future::ready(held).boxed(),
                None => waiting.boxed(),
            }
        });
        Place { live, turn, until: Instant::now() + limit.min(ANSWER_LIMIT).saturating_sub(MARGIN) }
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
