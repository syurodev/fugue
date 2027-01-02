//! The vault stamp of a request (FUG-520): the state of the vault the host made it in, against the state the app has
//! read. One made in an earlier state, or by another run of the vault, is from before a lock or may be: it is dropped.
//! One made in a state the app has not read yet waits for that read.

use fugue_hostlink::{AgentRequest, VaultEpoch};
use gpui::Context;

use super::{AgentEvent, AgentStore};

/// The most that wait for a read of the status; past it the oldest goes.
const MAX_AHEAD: usize = 32;

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Take,
    Drop,
    /// The status is to be read first.
    Ahead,
}

/// `stamp` against the state `read`. No incarnation: an older host, which stamps nothing.
fn verdict(stamp: &VaultEpoch, read: &VaultEpoch) -> Verdict {
    if stamp.0.is_empty() {
        Verdict::Take
    } else if stamp.0 != read.0 || stamp.1 < read.1 {
        Verdict::Drop
    } else if stamp.1 > read.1 {
        Verdict::Ahead
    } else {
        Verdict::Take
    }
}

/// A request that waits for the status.
pub(super) struct Ahead {
    pub(super) request: AgentRequest,
    /// The id the user asked by, for one they asked for (a card).
    pub(super) asked: Option<String>,
}

impl AgentStore {
    /// Takes a request that arrived, or not, by its stamp.
    pub(super) fn admit(&mut self, request: AgentRequest, asked: Option<String>, cx: &mut Context<Self>) {
        match verdict(&request.vault, &self.epoch(cx)) {
            Verdict::Take => self.take_in(request, asked, cx),
            Verdict::Drop => Self::drop_stamped(asked, cx),
            Verdict::Ahead => {
                if self.ahead.len() == MAX_AHEAD {
                    self.ahead.remove(0);
                }
                self.ahead.push(Ahead { request, asked });
                self.vault.update(cx, |vault, cx| vault.retry_status(cx));
            }
        }
    }

    fn take_in(&mut self, request: AgentRequest, asked: Option<String>, cx: &mut Context<Self>) {
        let held = self.hold(request, asked.is_some(), cx);
        if let Some(request_id) = asked.filter(|_| !held) {
            cx.emit(AgentEvent::Gone { request_id });
        }
    }

    /// A card the user pressed says that nothing came of it; anything else goes without a word.
    fn drop_stamped(asked: Option<String>, cx: &mut Context<Self>) {
        if let Some(request_id) = asked {
            cx.emit(AgentEvent::Unread { request_id });
        }
    }

    /// The vault stands in front of the app: every request held here is dropped.
    pub(crate) fn drop_held(&mut self, cx: &mut Context<Self>) {
        self.ahead.clear();
        if self.requests.clear() {
            self.timer = None;
            cx.notify();
        }
    }

    /// The vault locked, or changed without a frame that showed it: requests and what screens were given are dropped,
    /// but what the host stamped with the open state the vault has now.
    pub fn vault_changed(&mut self, cx: &mut Context<Self>) {
        let state = self.vault.read(cx).state();
        let since = state.can_mutate_secrets().then(|| state.epoch());
        if since.is_none() {
            self.ahead.clear();
        }
        if self.requests.forget_all(since.as_ref()) {
            self.timer = None;
            cx.notify();
        }
    }

    /// The vault said something: what waits for its state is looked at again. A read that failed, and a vault that is
    /// not open, drop it.
    pub(crate) fn status_read(&mut self, cx: &mut Context<Self>) {
        if self.ahead.is_empty() {
            return;
        }
        let state = self.vault.read(cx).state();
        let (read, open) = (state.epoch(), state.can_mutate_secrets());
        for Ahead { request, asked } in std::mem::take(&mut self.ahead) {
            match verdict(&request.vault, &read) {
                // The window may have moved while it waited: one the user did not ask for is then of no use.
                Verdict::Take if open && (asked.is_some() || self.watched() == Some(request.workspace_id.as_str())) => {
                    self.take_in(request, asked, cx);
                }
                Verdict::Ahead if open => self.ahead.push(Ahead { request, asked }),
                _ => Self::drop_stamped(asked, cx),
            }
        }
    }
}
