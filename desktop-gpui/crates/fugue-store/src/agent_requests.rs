//! The requests one window holds (FUG-514), as plain data: the latest per screen and target wins, a request that ran
//! out is gone, and the count is bounded. Time is passed in.

use fugue_hostlink::AgentRequest;

/// More than a workspace's sessions can ask for within the life of one request.
const MAX_HELD: usize = 32;

struct Held {
    request: AgentRequest,
    /// The frame has looked for a slot for it: once, so a slot the user closes does not come back.
    placed: bool,
    /// Its screen may take it only after a yes of the user. It stays so when the screen's edits are saved meanwhile:
    /// nothing appears on its own after that.
    asks: bool,
}

#[derive(Default)]
pub(crate) struct AgentRequests {
    /// Oldest first.
    held: Vec<Held>,
}

fn live(request: &AgentRequest, now_ms: i64) -> bool {
    now_ms < request.expires_at_ms
}

impl AgentRequests {
    /// Holds `request`, in place of one for the same screen and target. False when it ran out already.
    pub(crate) fn add(&mut self, request: AgentRequest, now_ms: i64) -> bool {
        if !live(&request, now_ms) {
            return false;
        }
        self.held.retain(|held| held.request.screen != request.screen || held.request.target != request.target);
        if self.held.len() == MAX_HELD {
            self.held.remove(0);
        }
        self.held.push(Held { request, placed: false, asks: false });
        true
    }

    /// Drops what ran out. True when something did.
    pub(crate) fn expire(&mut self, now_ms: i64) -> bool {
        let before = self.held.len();
        self.held.retain(|held| live(&held.request, now_ms));
        self.held.len() != before
    }

    /// When the next one runs out.
    pub(crate) fn next_expiry(&self) -> Option<i64> {
        self.held.iter().map(|held| held.request.expires_at_ms).min()
    }

    /// The requests, oldest first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &AgentRequest> {
        self.held.iter().map(|held| &held.request)
    }

    /// The screens of the requests nothing has looked for a slot for, oldest first, and marks them looked at.
    pub(crate) fn place(&mut self) -> Vec<String> {
        let fresh = self.held.iter_mut().filter(|held| !held.placed);
        fresh
            .map(|held| {
                held.placed = true;
                held.request.screen.clone()
            })
            .collect()
    }

    /// The requests that wait for a yes of the user (`true`), or for their screen (`false`), oldest first.
    pub(crate) fn waiting(&self, asks: bool) -> impl Iterator<Item = &AgentRequest> {
        self.held.iter().filter(move |held| held.asks == asks).map(|held| &held.request)
    }

    pub(crate) fn ask(&mut self, request_id: &str) -> bool {
        let found = self.held.iter_mut().find(|held| held.request.request_id == request_id && !held.asks);
        found.map(|held| held.asks = true).is_some()
    }

    /// Hands the request over, when it still waits and has not run out.
    pub(crate) fn take(&mut self, request_id: &str, now_ms: i64) -> Option<AgentRequest> {
        self.expire(now_ms);
        let at = self.held.iter().position(|held| held.request.request_id == request_id)?;
        Some(self.held.remove(at).request)
    }

    /// Drops everything. True when there was something.
    pub(crate) fn clear(&mut self) -> bool {
        let had = !self.held.is_empty();
        self.held.clear();
        had
    }
}

#[cfg(test)]
#[path = "agent_requests_tests.rs"]
mod tests;
