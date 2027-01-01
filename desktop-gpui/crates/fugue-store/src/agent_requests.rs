//! The requests one window holds (FUG-514), as plain data: the latest per screen and target wins, a request that ran
//! out is gone, and the count is bounded. Beside them, what each screen was last given. Time is passed in.

use fugue_hostlink::{AgentField, AgentRequest};

/// More than a workspace's sessions can ask for within the life of one request.
const MAX_HELD: usize = 32;

/// Why a request waits for a yes of the user.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskReason {
    /// The screen holds edits that are not saved.
    Unsaved,
    /// It fills a saved item that the session did not open itself.
    SavedItem,
}

/// A request a screen was given, kept so that a view can say who asked and mark what was filled. No `Debug`: the
/// fields hold values.
pub struct ShownRequest {
    pub request_id: String,
    pub screen: String,
    pub session_id: String,
    pub session_label: String,
    /// What the agent filled; empty for an open.
    pub fields: Vec<AgentField>,
}

#[derive(Clone, Copy)]
enum Waits {
    /// For its screen to be on screen, with the yes the user gave, if one was asked for.
    Screen { yes: Option<AskReason> },
    /// For a yes or a no. It stays so when the screen's edits are saved meanwhile: nothing appears on its own.
    Answer(AskReason),
}

struct Held {
    request: AgentRequest,
    /// The user asked for it (a card), so its slot opens as for a press.
    pressed: bool,
    /// It has had a slot: a slot the user closes after that does not come back.
    placed: bool,
    /// The user was told that there is no room for it.
    told: bool,
    waits: Waits,
}

#[derive(Default)]
pub(crate) struct AgentRequests {
    /// Oldest first.
    held: Vec<Held>,
    /// One for each screen at most.
    shown: Vec<ShownRequest>,
}

fn live(request: &AgentRequest, now_ms: i64) -> bool {
    now_ms < request.expires_at_ms
}

impl AgentRequests {
    /// Holds `request`, in place of one for the same screen and target. False when it ran out already.
    pub(crate) fn add(&mut self, request: AgentRequest, pressed: bool, now_ms: i64) -> bool {
        if !live(&request, now_ms) {
            return false;
        }
        self.held.retain(|held| held.request.screen != request.screen || held.request.target != request.target);
        if self.held.len() == MAX_HELD {
            self.held.remove(0);
        }
        self.held.push(Held { request, pressed, placed: false, told: false, waits: Waits::Screen { yes: None } });
        true
    }

    /// Drops what ran out. True when something did.
    pub(crate) fn expire(&mut self, now_ms: i64) -> bool {
        self.retain(|request| live(request, now_ms))
    }

    fn retain(&mut self, keep: impl Fn(&AgentRequest) -> bool) -> bool {
        let before = self.held.len();
        self.held.retain(|held| keep(&held.request));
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

    /// The requests that have had no slot yet, oldest first, and whether the user asked for each.
    pub(crate) fn unplaced(&self) -> impl Iterator<Item = (&AgentRequest, bool)> {
        self.held.iter().filter(|held| !held.placed).map(|held| (&held.request, held.pressed))
    }

    fn find(&mut self, request_id: &str) -> Option<&mut Held> {
        self.held.iter_mut().find(|held| held.request.request_id == request_id)
    }

    pub(crate) fn placed(&mut self, request_id: &str) {
        if let Some(held) = self.find(request_id) {
            held.placed = true;
        }
    }

    /// True the first time it is called for a request that is held.
    pub(crate) fn tell(&mut self, request_id: &str) -> bool {
        self.find(request_id).is_some_and(|held| !std::mem::replace(&mut held.told, true))
    }

    /// The requests that wait for their screen, oldest first, with the yes each has and whether the user asked for it.
    pub(crate) fn waiting(&self) -> impl Iterator<Item = (&AgentRequest, Option<AskReason>, bool)> {
        self.held.iter().filter_map(|held| match held.waits {
            Waits::Screen { yes } => Some((&held.request, yes, held.pressed)),
            Waits::Answer(_) => None,
        })
    }

    /// The requests that wait for a yes or a no, oldest first.
    pub(crate) fn asking(&self) -> impl Iterator<Item = (&AgentRequest, AskReason)> {
        self.held.iter().filter_map(|held| match held.waits {
            Waits::Answer(reason) => Some((&held.request, reason)),
            Waits::Screen { .. } => None,
        })
    }

    pub(crate) fn ask(&mut self, request_id: &str, reason: AskReason) -> bool {
        let found = self.find(request_id).filter(|held| matches!(held.waits, Waits::Screen { .. }));
        found.map(|held| held.waits = Waits::Answer(reason)).is_some()
    }

    /// The user said yes: the request waits for its screen again, and gets a slot if its one was closed.
    pub(crate) fn accept(&mut self, request_id: &str, now_ms: i64) -> bool {
        self.expire(now_ms);
        let Some(held) = self.find(request_id) else { return false };
        let Waits::Answer(reason) = held.waits else { return false };
        (held.waits, held.placed) = (Waits::Screen { yes: Some(reason) }, false);
        true
    }

    /// Hands the request over, when it still waits and has not run out.
    pub(crate) fn take(&mut self, request_id: &str, now_ms: i64) -> Option<AgentRequest> {
        self.expire(now_ms);
        let at = self.held.iter().position(|held| held.request.request_id == request_id)?;
        Some(self.held.remove(at).request)
    }

    /// Drops what is held for another workspace than `workspace_id`. True when there was something.
    pub(crate) fn keep_workspace(&mut self, workspace_id: &str) -> bool {
        self.retain(|request| request.workspace_id == workspace_id)
    }

    /// Drops every request that is held. True when there was one.
    pub(crate) fn clear(&mut self) -> bool {
        self.retain(|_| false)
    }

    /// The screen of `request` was given it: this replaces what it was given before.
    pub(crate) fn record(&mut self, request: &AgentRequest) {
        self.dismiss(&request.screen);
        self.shown.push(ShownRequest {
            request_id: request.request_id.clone(),
            screen: request.screen.clone(),
            session_id: request.session_id.clone(),
            session_label: request.session_label.clone(),
            fields: request.draft.clone(),
        });
    }

    pub(crate) fn shown(&self, screen: &str) -> Option<&ShownRequest> {
        self.shown.iter().find(|shown| shown.screen == screen)
    }

    /// True when there was something to forget.
    pub(crate) fn dismiss(&mut self, screen: &str) -> bool {
        let before = self.shown.len();
        self.shown.retain(|shown| shown.screen != screen);
        self.shown.len() != before
    }

    /// The sessions are gone: what they asked and what they filled goes with them. True when something did.
    pub(crate) fn forget_sessions(&mut self, session_ids: &[String]) -> bool {
        let held = self.retain(|request| !session_ids.contains(&request.session_id));
        let before = self.shown.len();
        self.shown.retain(|shown| !session_ids.contains(&shown.session_id));
        held || self.shown.len() != before
    }

    /// The vault changed: nothing of any request is kept. True when there was something.
    pub(crate) fn forget_all(&mut self) -> bool {
        let shown = !std::mem::take(&mut self.shown).is_empty();
        self.clear() || shown
    }
}

#[cfg(test)]
#[path = "agent_requests_tests.rs"]
mod tests;
