//! The approvals' state and every transition on it (FUG-416). It holds no GPUI and makes no call: each transition returns the
//! commands the store must send, so every rule is a plain test.
//!
//! The host decides how a request is shown and answered; this state keeps what the host does not: the latest list read, the
//! one click in flight per card, the failure to show, the call a lost connection may repeat, and which card shows its full
//! input. Reads are coalesced like the composer's: one at a time, a signal during one asks for one more, and an answer older
//! than the newest applied is dropped.

use std::time::{Duration, Instant};

use fugue_hostlink::{AnswerSpec, ApprovalRequest, ApprovalsCommand, Pending, QuestionsSpec, RpcFailure, SecretText};

use crate::approvals_draft::Draft;
use crate::approvals_sent::{Key, Sent};
use crate::failure_codes::is_transient;

/// A card whose position just changed ignores clicks for this long: the pointer was aimed at what stood there a moment ago
/// (a card above was answered and the rest moved up).
pub const MOVE_GUARD: Duration = Duration::from_millis(300);

/// Where a card stands. Every button of a card is off unless it is `Idle`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    /// A click was sent and has no answer yet.
    Inflight,
    /// The host took the answer. The card stays (off) until a read that started after that no longer lists it; `at` is the
    /// number the answer took when it came back.
    Answered {
        at: u64,
    },
}

/// One card: the host's request and what this client keeps for it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub request: ApprovalRequest,
    pub phase: Phase,
    /// The host's public code of the last failure; the view words it.
    pub error: Option<String>,
    /// "Show full" is open.
    pub expanded: bool,
    /// The answer being written to a question request.
    pub draft: Draft,
    /// The call a lost connection left to repeat: the whole answer, so its command id is reused only for the same call.
    retry: Option<Sent>,
    /// The click in flight: a reply is applied only if it carries this command id.
    inflight: Option<Sent>,
    /// When this card's position among the cards last changed (it ignores clicks for `MOVE_GUARD` after that). A new card
    /// has none.
    moved_at: Option<Instant>,
}

impl Entry {
    fn new(request: ApprovalRequest) -> Self {
        let draft = Draft::new(&request.card.questions);
        Self { request, phase: Phase::Idle, error: None, expanded: false, draft, retry: None, inflight: None, moved_at: None }
    }

    /// Starts an answer: the card is off until it is answered.
    fn begin(&mut self, sent: Sent) {
        self.phase = Phase::Inflight;
        self.error = None;
        self.inflight = Some(sent);
    }

    /// What a view keeps to draw a card that is leaving: nothing typed for it and no call to repeat.
    pub fn snapshot(&self) -> Self {
        Self { draft: Draft::new(&[]), retry: None, inflight: None, ..self.clone() }
    }

    /// True while the buttons are off: a click is in flight or the host took it and the card has not gone yet.
    pub fn busy(&self) -> bool {
        self.phase != Phase::Idle
    }
}

#[derive(Default)]
pub struct ApprovalsState {
    entries: Vec<Entry>,
    /// The newest read applied; an answer to an older one is dropped.
    applied: u64,
    reading: bool,
    dirty: bool,
    changed: bool,
    /// A list has been read at least once: a card that appears after that is guarded, one of the first list is not.
    loaded: bool,
    /// The first read failed and none has succeeded: there is nothing to wait for.
    failed: bool,
    /// The time of the operation in progress, set by the store before each one (`None` in a test that sets none: no guard).
    now: Option<Instant>,
}

impl ApprovalsState {
    /// The cards of one session, in the order the host listed them.
    pub fn for_session<'a>(&'a self, session_id: &'a str) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries.iter().filter(move |e| e.request.session_id == session_id)
    }

    /// Every pending request, in the host's order: the Inbox's list.
    pub fn all(&self) -> impl Iterator<Item = &Entry> + '_ {
        self.entries.iter()
    }

    pub fn entry(&self, request_id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.request.request_id == request_id)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The host's list has been read at least once; until then an empty list says nothing.
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// The first read failed.
    pub fn failed(&self) -> bool {
        self.failed && !self.loaded
    }

    /// The Retry of a failed first read.
    pub fn retry(&mut self) -> Vec<ApprovalsCommand> {
        self.failed = false;
        self.signal()
    }

    /// The demo has no host: its list is what it holds. `false` stands for a list not answered yet.
    pub(crate) fn set_loaded(&mut self, loaded: bool) {
        self.loaded = loaded;
    }

    /// Sets the time of the operation that follows.
    pub fn tick(&mut self, now: Instant) {
        self.now = Some(now);
    }

    /// True while the card's position has just changed.
    fn guarded(&self, entry: &Entry) -> bool {
        match (self.now, entry.moved_at) {
            (Some(now), Some(moved)) => now.saturating_duration_since(moved) < MOVE_GUARD,
            _ => false,
        }
    }

    /// Whether a click on this card would be ignored for the moment; a view may show it as off.
    pub fn is_guarded(&self, request_id: &str) -> bool {
        self.entry(request_id).is_some_and(|e| self.guarded(e))
    }

    /// The draft of a question request, to change what is chosen or typed.
    pub fn draft_mut(&mut self, request_id: &str) -> Option<&mut Draft> {
        self.entry_mut(request_id).map(|e| &mut e.draft)
    }

    fn entry_mut(&mut self, request_id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|e| e.request.request_id == request_id)
    }

    // ---- reads ----

    /// The `interaction` topic moved (or the connection came back): read the list. One read runs at a time; a signal that
    /// arrives during it asks for one more when it ends.
    pub fn signal(&mut self) -> Vec<ApprovalsCommand> {
        if self.reading {
            self.dirty = true;
            return Vec::new();
        }
        self.reading = true;
        vec![ApprovalsCommand::Read]
    }

    fn next_round(&mut self) -> Vec<ApprovalsCommand> {
        self.reading = false;
        if std::mem::take(&mut self.dirty) {
            return self.signal();
        }
        Vec::new()
    }

    /// A read answered. `seq` is the number it took when it started: one older than the newest applied is dropped, so a
    /// slow answer never overwrites a newer one. A failed read keeps the list shown.
    pub fn on_pending(&mut self, seq: u64, result: Result<Box<Pending>, RpcFailure>) -> Vec<ApprovalsCommand> {
        match result {
            Ok(pending) if seq >= self.applied => {
                self.applied = seq;
                self.merge(seq, pending.requests);
            }
            Ok(_) => {}
            Err(_) if !self.loaded => {
                self.failed = true;
                self.changed = true;
            }
            Err(_) => {}
        }
        self.next_round()
    }

    /// The host's list is the truth: a card it no longer lists goes, one it lists keeps what this client holds for it. A card of
    /// another incarnation is a new one. `changed` is set only if something a card draws moved.
    fn merge(&mut self, seq: u64, requests: Vec<ApprovalRequest>) {
        let mut old: Vec<Option<Entry>> = std::mem::take(&mut self.entries).into_iter().map(Some).collect();
        let mut changed = old.len() != requests.len();
        // The sessions that gained or lost a card. Their cards stand in one region that keeps its bottom edge, so each
        // of them moves, the ones above the change included.
        let mut reshaped: Vec<String> = Vec::new();
        let now = self.now;
        // The first place where a card was added, moved or changed: it and every card after it may sit under a pointer that
        // aimed at something else, and each ignores clicks for a moment.
        let mut dirty_from: Option<usize> = None;
        let mut next = Vec::with_capacity(requests.len());
        for (i, request) in requests.into_iter().enumerate() {
            let found = old.iter().position(|e| {
                e.as_ref().is_some_and(|e| e.request.request_id == request.request_id && e.request.incarnation == request.incarnation)
            });
            let Some((at, mut entry)) = found.and_then(|at| old[at].take().map(|e| (at, e))) else {
                changed = true;
                dirty_from.get_or_insert(i);
                reshaped.push(request.session_id.clone());
                next.push(Entry::new(request));
                continue;
            };
            if at != i || entry.request != request {
                dirty_from.get_or_insert(i);
            }
            changed |= at != i || entry.request != request;
            if entry.request.card.questions != request.card.questions {
                entry.draft = Draft::new(&request.card.questions);
            }
            entry.request = request;
            // A read that started after the answer came back and still lists the request: it is open again.
            if matches!(entry.phase, Phase::Answered { at } if seq > at) {
                entry.phase = Phase::Idle;
                changed = true;
                dirty_from.get_or_insert(i);
            }
            next.push(entry);
        }
        // A removal shows in a list of all requests as the cards after it moving up, which the position check above
        // catches; in a session's region it moves the cards on either side of it.
        reshaped.extend(old.into_iter().flatten().map(|gone| gone.request.session_id));
        if self.loaded {
            let from = dirty_from.unwrap_or(next.len());
            for (i, entry) in next.iter_mut().enumerate() {
                if i >= from || reshaped.contains(&entry.request.session_id) {
                    entry.moved_at = now;
                }
            }
        }
        // The first list is news even when it is empty: the placeholder gives way.
        changed |= !self.loaded;
        self.loaded = true;
        self.failed = false;
        self.entries = next;
        self.changed |= changed;
    }

    /// Whether a read changed what the cards draw since this was last asked.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    // ---- answers ----

    /// A click on an action of a card. `fresh` is a new command id; it is used unless this is the repeat of a call a lost
    /// connection left: the same request, incarnation, outcome and option. `None` when the card or action is unknown or the
    /// card is busy, so a second click sends nothing.
    pub fn answer(&mut self, request_id: &str, action_id: &str, fresh: &str) -> Option<ApprovalsCommand> {
        let guarded = self.is_guarded(request_id);
        let entry = self.entry_mut(request_id)?;
        if entry.busy() || guarded {
            return None;
        }
        // A question's cancel is not among its actions: the host names it apart.
        let card = &entry.request.card;
        let action = card.actions.iter().chain(card.cancel_action.as_ref()).find(|a| a.id == action_id)?;
        let mut spec = AnswerSpec {
            command_id: fresh.to_owned(),
            incarnation: entry.request.incarnation.clone(),
            request_id: entry.request.request_id.clone(),
            outcome: action.outcome.clone(),
            option_id: action.option_id.clone(),
        };
        let key = Key::of(&spec);
        if let Some(again) = entry.retry.take().filter(|r| r.key.as_ref() == Some(&key)) {
            spec.command_id = again.command_id;
        }
        entry.begin(Sent { command_id: spec.command_id.clone(), key: Some(key) });
        Some(ApprovalsCommand::Answer(spec))
    }

    /// The submit of a question request. `listed` says whether a saved secret is still offered; `read_secret` reads the value typed
    /// for a question, once. `None` (nothing sent, nothing read) unless the card is idle, its position is settled and every rule
    /// of the host holds. Whatever was typed for a secret is forgotten here: after this the view empties its fields, and a failure
    /// asks for the value again.
    pub fn submit(
        &mut self,
        request_id: &str,
        fresh: &str,
        listed: &dyn Fn(&str) -> bool,
        read_secret: impl FnMut(&str) -> SecretText,
    ) -> Option<ApprovalsCommand> {
        let guarded = self.is_guarded(request_id);
        let entry = self.entry_mut(request_id)?;
        if entry.busy() || guarded {
            return None;
        }
        let replies = entry.draft.replies(&entry.request.card.questions, listed, read_secret)?;
        let mut spec = QuestionsSpec {
            command_id: fresh.to_owned(),
            incarnation: entry.request.incarnation.clone(),
            request_id: entry.request.request_id.clone(),
            replies,
        };
        let key = spec.key().map(Key::Form);
        if let Some(again) = entry.retry.take().filter(|r| key.is_some() && r.key == key) {
            spec.command_id = again.command_id;
        }
        entry.draft.clear_secret_values();
        entry.begin(Sent { command_id: spec.command_id.clone(), key });
        Some(ApprovalsCommand::AnswerQuestions(spec))
    }

    /// An answer came back. A reply to any command but the one in flight (a late one from an earlier click) is ignored.
    /// Taken: the card waits, off, for the read that drops it, and one is asked for at once. Refused: the host's code shows
    /// inline and the buttons are on again; a lost connection keeps the answer for a repeat of the same click, any other
    /// failure is final and the next click is a new call. A read follows either way (the request may be gone).
    pub fn on_answered(&mut self, request_id: &str, command_id: &str, seq: u64, result: Result<(), RpcFailure>) -> Vec<ApprovalsCommand> {
        let Some(entry) = self.entry_mut(request_id) else { return Vec::new() };
        if entry.phase != Phase::Inflight || entry.inflight.as_ref().is_none_or(|s| s.command_id != command_id) {
            return Vec::new();
        }
        let sent = entry.inflight.take();
        match result {
            Ok(()) => {
                entry.phase = Phase::Answered { at: seq };
                entry.error = None;
                entry.retry = None;
            }
            Err(failure) => {
                entry.phase = Phase::Idle;
                entry.retry = sent.filter(|s| s.key.is_some() && is_transient(&failure.code));
                entry.error = Some(failure.code);
                // The error line makes the card taller: the cards after it move down.
                if let Some(at) = self.entries.iter().position(|e| e.request.request_id == request_id) {
                    let now = self.now;
                    self.entries.iter_mut().skip(at + 1).for_each(|e| e.moved_at = now);
                }
            }
        }
        self.signal()
    }

    /// "Show full" / "Show less".
    pub fn toggle_full(&mut self, request_id: &str) {
        if let Some(entry) = self.entry_mut(request_id) {
            entry.expanded = !entry.expanded;
        }
    }

    /// The connection was lost and came back: a click in flight will not answer. Its card is open again with the call
    /// remembered, so the next click on the same action repeats it under the same id (the host dedupes by it).
    pub fn reconnected(&mut self) -> Vec<ApprovalsCommand> {
        for entry in &mut self.entries {
            if entry.phase == Phase::Inflight {
                entry.phase = Phase::Idle;
                entry.retry = entry.inflight.take();
                // The click may have landed before the connection went: say so, in the words of a lost call.
                entry.error = Some("unavailable".to_owned());
            }
        }
        self.reading = false;
        self.dirty = false;
        self.signal()
    }
}
