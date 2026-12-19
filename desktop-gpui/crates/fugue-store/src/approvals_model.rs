//! The approvals' state and every transition on it (FUG-416). It holds no GPUI and makes no call: each transition returns the
//! commands the store must send, so every rule is a plain test.
//!
//! The host decides how a request is shown and answered; this state keeps what the host does not: the latest list read, the
//! one click in flight per card, the failure to show, the call a lost connection may repeat, and which card shows its full
//! input. Reads are coalesced like the composer's: one at a time, a signal during one asks for one more, and an answer older
//! than the newest applied is dropped.

use fugue_hostlink::{AnswerSpec, ApprovalRequest, ApprovalsCommand, Pending, RpcFailure};

use crate::composer_words::is_transient;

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

/// The call a lost connection left to repeat under the same command id.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Retry {
    action_id: String,
    command_id: String,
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
    retry: Option<Retry>,
    /// The id the click in flight went under, kept so a lost connection can repeat it.
    inflight: Option<Retry>,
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

#[derive(Default)]
pub struct ApprovalsState {
    entries: Vec<Entry>,
    /// The newest read applied; an answer to an older one is dropped.
    applied: u64,
    reading: bool,
    dirty: bool,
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

    /// The host's list is the truth: a card it no longer lists goes, one it lists keeps what this client holds for it.
    fn merge(&mut self, seq: u64, requests: Vec<ApprovalRequest>) {
        let mut old = std::mem::take(&mut self.entries);
        self.entries = requests
            .into_iter()
            .map(|request| {
                let Some(at) =
                    old.iter().position(|e| e.request.request_id == request.request_id && e.request.incarnation == request.incarnation)
                else {
                    return Entry::new(request);
                };
                let mut entry = old.swap_remove(at);
                entry.request = request;
                // A read that started after the answer came back and still lists the request: it is open again.
                if matches!(entry.phase, Phase::Answered { at } if seq > at) {
                    entry.phase = Phase::Idle;
                }
                entry
            })
            .collect();
    }

    // ---- answers ----

    /// A click on an action of a card. `fresh` is a new command id; it is used unless this is the repeat of a call a lost
    /// connection left. `None` when the card or action is unknown or the card is busy, so a second click sends nothing.
    pub fn answer(&mut self, request_id: &str, action_id: &str, fresh: &str) -> Option<ApprovalsCommand> {
        let entry = self.entry_mut(request_id)?;
        if entry.busy() {
            return None;
        }
        let action = entry.request.card.actions.iter().find(|a| a.id == action_id)?.clone();
        let command_id = match entry.retry.take() {
            Some(r) if r.action_id == action.id => r.command_id,
            _ => fresh.to_owned(),
        };
        entry.phase = Phase::Inflight;
        entry.error = None;
        entry.inflight = Some(Retry { action_id: action.id, command_id: command_id.clone() });
        Some(ApprovalsCommand::Answer(AnswerSpec {
            command_id,
            incarnation: entry.request.incarnation.clone(),
            request_id: entry.request.request_id.clone(),
            outcome: action.outcome,
            option_id: action.option_id,
        }))
    }

    /// An answer came back. Taken: the card waits, off, for the read that drops it, and one is asked for at once. Refused:
    /// the host's code shows inline and the buttons are on again; a lost connection keeps the command id for a repeat of the
    /// same click, any other failure is final and the next click is a new call. A read follows either way (the request may
    /// be gone).
    pub fn on_answered(&mut self, request_id: &str, seq: u64, result: Result<(), RpcFailure>) -> Vec<ApprovalsCommand> {
        let Some(entry) = self.entry_mut(request_id) else { return Vec::new() };
        if entry.phase != Phase::Inflight {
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
            }
        }
        self.reading = false;
        self.dirty = false;
        self.signal()
    }
}
