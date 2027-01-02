//! The requests one window holds (FUG-514), as plain data: the latest per screen and target wins, a request that ran
//! out is gone, and the count is bounded. Beside them, what screens were given and still hold. Time is passed in.
//!
//! The host's expiry is for delivery: a question that is on screen waits for the user's answer however long it takes
//! (FUG-515). One that no slot draws runs out as any request does.

use std::rc::Rc;

use fugue_hostlink::{AgentRequest, VaultEpoch};

/// More than a workspace's sessions can ask for within the life of one request.
const MAX_HELD: usize = 32;
/// How long a request the user said yes to has to reach its screen.
const ANSWERED_MS: i64 = 30_000;

/// Why a request waits for a yes of the user. More than one may hold, and one question then names them all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AskReason {
    /// The screen holds edits that are not saved.
    pub unsaved: bool,
    /// It fills a saved item that the session did not open itself.
    pub saved_item: bool,
    /// Showing it takes the view, and what follows it, to another workspace than the one shown.
    pub elsewhere: bool,
}

impl AskReason {
    /// True while there is something to ask.
    pub fn any(self) -> bool {
        self.unsaved || self.saved_item || self.elsewhere
    }

    fn with(self, other: Self) -> Self {
        let (unsaved, saved_item) = (self.unsaved || other.unsaved, self.saved_item || other.saved_item);
        Self { unsaved, saved_item, elsewhere: self.elsewhere || other.elsewhere }
    }
}

struct Held {
    request: Rc<AgentRequest>,
    /// The user asked for it (a card), so its slot opens as for a press.
    pressed: bool,
    /// It has had a slot: a slot the user closes after that does not come back.
    placed: bool,
    /// What the user has said yes to.
    agreed: AskReason,
    /// The question it waits with, if one: else it waits for its screen to be on screen. It stays so when the
    /// screen's edits are saved meanwhile: nothing appears on its own.
    asks: Option<AskReason>,
    /// Past this it is dropped, unless its question is on screen.
    until: i64,
    /// A slot draws its question now.
    on_screen: bool,
    /// It took the place of a draft the user had on screen.
    newer: bool,
}

impl Held {
    /// A question the user is looking at does not run out.
    fn waits_for_user(&self) -> bool {
        self.asks.is_some() && self.on_screen
    }
}

/// What a screen was given.
struct Shown {
    request: Rc<AgentRequest>,
    /// The user closed its banner. The page may still hold what was filled, so the request stays.
    dismissed: bool,
    newer: bool,
}

#[derive(Default)]
pub(crate) struct AgentRequests {
    /// Oldest first.
    held: Vec<Held>,
    /// What screens were given and their views still hold, so that a view can say who asked and compare what was
    /// filled.
    shown: Vec<Shown>,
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
        let same = |other: &AgentRequest| other.screen == request.screen && other.target == request.target;
        let drafted = |other: &AgentRequest| same(other) && !other.draft.is_empty();
        let newer = !request.draft.is_empty()
            && (self.held.iter().any(|held| drafted(&held.request) && (held.newer || held.waits_for_user()))
                || self.shown.iter().any(|shown| drafted(&shown.request)));
        self.held.retain(|held| !same(&held.request));
        if self.held.len() == MAX_HELD {
            let oldest = self.held.iter().position(|held| !held.waits_for_user()).unwrap_or(0);
            self.held.remove(oldest);
        }
        let (until, agreed) = (request.expires_at_ms, AskReason::default());
        let request = Rc::new(request);
        self.held.push(Held { request, pressed, placed: false, agreed, asks: None, until, on_screen: false, newer });
        true
    }

    /// Drops what ran out. True when something did.
    pub(crate) fn expire(&mut self, now_ms: i64) -> bool {
        let before = self.held.len();
        self.held.retain(|held| held.waits_for_user() || now_ms < held.until);
        self.held.len() != before
    }

    /// The questions that a slot draws are those of `request_ids`. True when that changed for one.
    pub(crate) fn set_on_screen(&mut self, request_ids: &[String]) -> bool {
        let mut changed = false;
        for held in &mut self.held {
            let on_screen = held.asks.is_some() && request_ids.contains(&held.request.request_id);
            changed |= std::mem::replace(&mut held.on_screen, on_screen) != on_screen;
        }
        changed
    }

    fn retain(&mut self, keep: impl Fn(&AgentRequest) -> bool) -> bool {
        let before = self.held.len();
        self.held.retain(|held| keep(&held.request));
        self.held.len() != before
    }

    /// When the next one runs out.
    pub(crate) fn next_expiry(&self) -> Option<i64> {
        self.held.iter().filter(|held| !held.waits_for_user()).map(|held| held.until).min()
    }

    /// The requests, oldest first.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &AgentRequest> {
        self.held.iter().map(|held| &*held.request)
    }

    /// The requests that have had no slot yet, oldest first, and whether the user asked for each.
    pub(crate) fn unplaced(&self) -> impl Iterator<Item = (&Rc<AgentRequest>, bool)> {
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

    /// The requests that wait for their screen, oldest first, with what the user has agreed to for each and whether
    /// the user asked for it.
    pub(crate) fn waiting(&self) -> impl Iterator<Item = (&Rc<AgentRequest>, AskReason, bool)> {
        self.held.iter().filter(|held| held.asks.is_none()).map(|held| (&held.request, held.agreed, held.pressed))
    }

    /// The requests that wait for a yes or a no, oldest first.
    pub(crate) fn asking(&self) -> impl Iterator<Item = (&Rc<AgentRequest>, AskReason)> {
        self.held.iter().filter_map(|held| Some((&held.request, held.asks?)))
    }

    /// The request waits for a yes to `reason`. False when it is gone, or asks already.
    pub(crate) fn ask(&mut self, request_id: &str, reason: AskReason) -> bool {
        let found = self.find(request_id).filter(|held| held.asks.is_none());
        found.map(|held| held.asks = Some(reason)).is_some()
    }

    /// The user said yes: the request waits for its screen again, and gets a slot if its one was closed.
    pub(crate) fn accept(&mut self, request_id: &str, now_ms: i64) -> bool {
        self.expire(now_ms);
        let Some(held) = self.find(request_id) else { return false };
        let Some(reason) = held.asks.take() else { return false };
        (held.agreed, held.placed, held.on_screen) = (held.agreed.with(reason), false, false);
        held.until = held.until.max(now_ms.saturating_add(ANSWERED_MS));
        true
    }

    /// Hands the request over, when it still waits and has not run out.
    pub(crate) fn take(&mut self, request_id: &str, now_ms: i64) -> Option<Rc<AgentRequest>> {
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

    /// True when this request took the place of a draft the user had on screen.
    pub(crate) fn newer(&self, request_id: &str) -> bool {
        self.held.iter().any(|held| held.request.request_id == request_id && held.newer)
            || self.shown.iter().any(|shown| shown.request.request_id == request_id && shown.newer)
    }

    /// The screen of `request` is being given it. What it was given before stays until `keep_shown` finds that no view
    /// holds it: a screen may refuse the new one and keep its page.
    pub(crate) fn record(&mut self, request: Rc<AgentRequest>, newer: bool) {
        self.shown.retain(|shown| shown.request.request_id != request.request_id);
        self.shown.push(Shown { request, dismissed: false, newer });
    }

    pub(crate) fn shown(&self, request_id: &str) -> Option<&Rc<AgentRequest>> {
        self.shown.iter().find(|shown| shown.request.request_id == request_id).map(|shown| &shown.request)
    }

    pub(crate) fn dismissed(&self, request_id: &str) -> bool {
        self.shown.iter().any(|shown| shown.request.request_id == request_id && shown.dismissed)
    }

    /// Marks the banner of this request closed. True when that is news.
    pub(crate) fn dismiss(&mut self, request_id: &str) -> bool {
        let found = self.shown.iter_mut().find(|shown| shown.request.request_id == request_id && !shown.dismissed);
        found.map(|shown| shown.dismissed = true).is_some()
    }

    /// Forgets what no page holds any more: all but the requests of `held`. True when something went.
    pub(crate) fn keep_shown(&mut self, held: &[String]) -> bool {
        let before = self.shown.len();
        self.shown.retain(|shown| held.contains(&shown.request.request_id));
        self.shown.len() != before
    }

    /// The sessions are gone: what they asked for goes with them. A page they filled is still filled, so its record
    /// stays while the view holds it. True when something went.
    pub(crate) fn forget_sessions(&mut self, session_ids: &[String]) -> bool {
        self.retain(|request| !session_ids.contains(&request.session_id))
    }

    /// The vault changed: nothing of any request is kept, but one the host stamped with the state the vault has
    /// `since` then, which was made after the change. True when something went.
    pub(crate) fn forget_all(&mut self, since: Option<&VaultEpoch>) -> bool {
        let shown = !std::mem::take(&mut self.shown).is_empty();
        let made_since = |request: &AgentRequest| since.is_some_and(|since| !since.0.is_empty() && request.vault == *since);
        self.retain(made_since) || shown
    }
}

#[cfg(test)]
#[path = "agent_requests_tests.rs"]
mod tests;
