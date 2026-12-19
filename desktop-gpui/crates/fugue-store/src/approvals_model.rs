//! The approvals' state and every transition on it (FUG-416). It holds no GPUI and makes no call: each transition returns the
//! commands the store must send, so every rule is a plain test.
//!
//! The host decides how a request is shown and answered; this state keeps what the host does not: the latest list read, the
//! one click in flight per card, the failure to show, the call a lost connection may repeat, and which card shows its full
//! input. Reads are coalesced like the composer's: one at a time, a signal during one asks for one more, and an answer older
//! than the newest applied is dropped.

use fugue_hostlink::{AnswerSpec, ApprovalRequest, ApprovalsCommand, Pending, RpcFailure};

use crate::failure_codes::is_transient;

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
    /// The call a lost connection left to repeat: the whole answer, so its command id is reused only for the same request,
    /// incarnation, outcome and option.
    retry: Option<AnswerSpec>,
    /// The click in flight: a reply is applied only if it carries this command id.
    inflight: Option<AnswerSpec>,
}

impl Entry {
    fn new(request: ApprovalRequest) -> Self {
        Self { request, phase: Phase::Idle, error: None, expanded: false, retry: None, inflight: None }
    }

    /// True while the buttons are off: a click is in flight or the host took it and the card has not gone yet.
    pub fn busy(&self) -> bool {
        self.phase != Phase::Idle
    }
}

/// Whether two answers are the same call: everything but the command id.
fn same_answer(a: &AnswerSpec, b: &AnswerSpec) -> bool {
    (&a.request_id, &a.incarnation, &a.outcome, &a.option_id) == (&b.request_id, &b.incarnation, &b.outcome, &b.option_id)
}

#[derive(Default)]
pub struct ApprovalsState {
    entries: Vec<Entry>,
    /// The newest read applied; an answer to an older one is dropped.
    applied: u64,
    reading: bool,
    dirty: bool,
    changed: bool,
}

impl ApprovalsState {
    /// The cards of one session, in the order the host listed them.
    pub fn for_session<'a>(&'a self, session_id: &'a str) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries.iter().filter(move |e| e.request.session_id == session_id)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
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
        if let Ok(pending) = result {
            if seq >= self.applied {
                self.applied = seq;
                self.merge(seq, pending.requests);
            }
        }
        self.next_round()
    }

    /// The host's list is the truth: a card it no longer lists goes, one it lists keeps what this client holds for it. A card of
    /// another incarnation is a new one. `changed` is set only if something a card draws moved.
    fn merge(&mut self, seq: u64, requests: Vec<ApprovalRequest>) {
        let mut old: Vec<Option<Entry>> = std::mem::take(&mut self.entries).into_iter().map(Some).collect();
        let mut changed = old.len() != requests.len();
        let mut next = Vec::with_capacity(requests.len());
        for (i, request) in requests.into_iter().enumerate() {
            let found = old.iter().position(|e| {
                e.as_ref().is_some_and(|e| e.request.request_id == request.request_id && e.request.incarnation == request.incarnation)
            });
            let Some((at, mut entry)) = found.and_then(|at| old[at].take().map(|e| (at, e))) else {
                changed = true;
                next.push(Entry::new(request));
                continue;
            };
            changed |= at != i || entry.request != request;
            entry.request = request;
            // A read that started after the answer came back and still lists the request: it is open again.
            if matches!(entry.phase, Phase::Answered { at } if seq > at) {
                entry.phase = Phase::Idle;
                changed = true;
            }
            next.push(entry);
        }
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
        let entry = self.entry_mut(request_id)?;
        if entry.busy() {
            return None;
        }
        let action = entry.request.card.actions.iter().find(|a| a.id == action_id)?;
        let mut spec = AnswerSpec {
            command_id: fresh.to_owned(),
            incarnation: entry.request.incarnation.clone(),
            request_id: entry.request.request_id.clone(),
            outcome: action.outcome.clone(),
            option_id: action.option_id.clone(),
        };
        if let Some(again) = entry.retry.take().filter(|r| same_answer(r, &spec)) {
            spec.command_id = again.command_id;
        }
        entry.phase = Phase::Inflight;
        entry.error = None;
        entry.inflight = Some(spec.clone());
        Some(ApprovalsCommand::Answer(spec))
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
                entry.retry = sent.filter(|_| is_transient(&failure.code));
                entry.error = Some(failure.code);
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
