//! One record per request the user is asked to start, under one lock. Waiting is an entry of the
//! host's owner of requests, which tells here how it ended; from the start on, the record alone
//! knows. Lock order: that owner, then these records, so nothing here calls it.
//!
//! The content of a request is kept only while it waits, and no text survives a lock of the vault.
//! Names, counts and codes stay until the session ends.

use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::future::Future;
use std::hash::BuildHasher;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use crate::action::{Action, Outcome};
use crate::edited::Edit;
use crate::ports::UiEvent;
use crate::value::{Draft, Saved, Target};
use crate::MAX_FINISHED;

/// Where a request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestState {
    /// The user has not started it.
    Waiting,
    Running,
    /// It ran; the outcome may be an error.
    Done,
    /// The user said no. Nothing ran.
    Declined,
    /// Not started in time. Nothing ran.
    Expired,
    /// Taken back before it ran.
    Withdrawn,
    /// It was started and its result is lost: it may have changed something.
    OutcomeUnknown,
}

impl RequestState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Declined => "declined",
            Self::Expired => "expired",
            Self::Withdrawn => "withdrawn",
            Self::OutcomeUnknown => "outcome_unknown",
        }
    }

    pub(crate) fn finished(self) -> bool {
        !matches!(self, Self::Waiting | Self::Running)
    }
}

/// How the owner ended a request that was never started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Declined,
    Expired,
    Withdrawn,
}

impl From<End> for RequestState {
    fn from(end: End) -> Self {
        match end {
            End::Declined => Self::Declined,
            End::Expired => Self::Expired,
            End::Withdrawn => Self::Withdrawn,
        }
    }
}

/// What was asked, kept while the request waits.
#[derive(Clone)]
pub(crate) struct Asked {
    pub(crate) event: UiEvent,
    /// The saved values of the item then: what the user ran is compared with them.
    pub(crate) saved: Saved,
}

/// What the audit and the module need of a record. No content.
#[derive(Clone)]
pub(crate) struct Who {
    pub(crate) session: String,
    pub(crate) workspace: String,
    pub(crate) action: Arc<Action>,
}

struct Record {
    who: Who,
    /// A keyed hash of what the agent sent, so that the same ask is known after its content went.
    key: u64,
    state: RequestState,
    asked: Option<Asked>,
    progress: String,
    outcome: Option<Outcome>,
    edited: Vec<Edit>,
    /// The agent was told the end.
    told: bool,
    /// The vault locked since the request was made: no text is taken any more.
    hushed: bool,
    /// When it finished, among all that did.
    finished: u64,
    /// The wait that counts: a newer one ends the older.
    wait: u64,
    waker: Option<Waker>,
}

impl Record {
    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }

    fn hush(&mut self) {
        self.hushed = true;
        self.asked = None;
        self.progress.clear();
        self.edited.clear();
        if let Some(outcome) = &mut self.outcome {
            hush(outcome);
        }
    }
}

/// Keeps the result, the counts and the codes.
fn hush(outcome: &mut Outcome) {
    outcome.fields.clear();
    if let Some((_, message)) = &mut outcome.error {
        message.clear();
    }
    outcome.items.iter_mut().for_each(hush);
}

/// What the agent may be told of a record, before it is masked and bounded.
pub(crate) struct Snapshot {
    pub(crate) state: RequestState,
    pub(crate) progress: String,
    pub(crate) outcome: Option<Outcome>,
    pub(crate) edited: Vec<Edit>,
}

#[derive(Default)]
struct Kept {
    records: HashMap<String, Record>,
    finished: u64,
}

impl Kept {
    /// Moves one record on and wakes its wait. A finished one drops the content and may push the
    /// session's oldest out.
    fn to(&mut self, id: &str, state: RequestState) -> Option<Who> {
        let record = self.records.get_mut(id)?;
        record.state = state;
        record.asked = None;
        record.wake();
        let who = record.who.clone();
        if state.finished() {
            record.progress.clear();
            self.finished += 1;
            record.finished = self.finished;
            self.prune(&who.session);
        }
        Some(who)
    }

    fn prune(&mut self, session: &str) {
        let own = self.records.iter().filter(|(_, record)| record.who.session == session && record.state.finished());
        let mut done: Vec<(u64, String)> = own.map(|(id, record)| (record.finished, id.clone())).collect();
        done.sort_unstable();
        for (_, id) in done.iter().take(done.len().saturating_sub(MAX_FINISHED)) {
            self.records.remove(id);
        }
    }

    /// The record, while it stands at `state`.
    fn at(&mut self, id: &str, state: RequestState) -> Option<&mut Record> {
        self.records.get_mut(id).filter(|record| record.state == state)
    }
}

#[derive(Default)]
pub(crate) struct Requests {
    kept: Mutex<Kept>,
    keys: RandomState,
}

impl Requests {
    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The same action, target and draft give the same key.
    pub(crate) fn key(&self, action: &str, target: &Target, draft: &Draft) -> u64 {
        self.keys.hash_one((action, target, draft))
    }

    /// The request of the session that the same ask belongs to: one that has not ended, or one
    /// whose end the agent never heard. There is at most one: a new one is made only without it.
    pub(crate) fn same(&self, session: &str, key: u64) -> Option<String> {
        let kept = self.kept();
        let open = |record: &Record| !record.state.finished() || !record.told;
        let same = kept.records.iter().find(|(_, record)| record.who.session == session && record.key == key && open(record));
        same.map(|(id, _)| id.clone())
    }

    /// The requests of the session that are at `state`.
    pub(crate) fn count(&self, session: &str, state: RequestState) -> usize {
        self.kept().records.values().filter(|record| record.who.session == session && record.state == state).count()
    }

    /// Keeps a new request, unless what it was made under no longer holds. `present` says whether
    /// it does. It is asked under the lock of the records: a lock of the vault or an end of the
    /// session that comes after the answer waits for that lock and then reaches the record, so a
    /// race leaves nothing behind.
    pub(crate) fn insert(&self, id: String, who: Who, key: u64, asked: Asked, present: impl FnOnce() -> bool) -> bool {
        let mut kept = self.kept();
        if !present() {
            return false;
        }
        let record = Record {
            who,
            key,
            state: RequestState::Waiting,
            asked: Some(asked),
            progress: String::new(),
            outcome: None,
            edited: Vec::new(),
            told: false,
            hushed: false,
            finished: 0,
            wait: 0,
            waker: None,
        };
        kept.records.insert(id, record);
        true
    }

    /// Who the request is of and where it stands, with what was asked while it waits.
    pub(crate) fn lookup(&self, id: &str) -> Option<(Who, RequestState, Option<Asked>)> {
        self.kept().records.get(id).map(|record| (record.who.clone(), record.state, record.asked.clone()))
    }

    /// The owner ended a request that waited. Anything else is left as it is.
    pub(crate) fn end(&self, id: &str, end: End) -> Option<Who> {
        let mut kept = self.kept();
        kept.at(id, RequestState::Waiting)?;
        kept.to(id, end.into())
    }

    /// The user started it with `edited` changes. A record the vault's lock reached keeps none.
    pub(crate) fn start(&self, id: &str, edited: Vec<Edit>) {
        let mut kept = self.kept();
        let Some(record) = kept.at(id, RequestState::Waiting) else { return };
        if !record.hushed {
            record.edited = edited;
        }
        kept.to(id, RequestState::Running);
    }

    pub(crate) fn progress(&self, id: &str, line: String) {
        if let Some(record) = self.kept().at(id, RequestState::Running).filter(|record| !record.hushed) {
            record.progress = line;
        }
    }

    pub(crate) fn finish(&self, id: &str, mut outcome: Outcome) -> Option<Who> {
        let mut kept = self.kept();
        let record = kept.at(id, RequestState::Running)?;
        if record.hushed {
            hush(&mut outcome);
        }
        record.outcome = Some(outcome);
        kept.to(id, RequestState::Done)
    }

    /// Its handle went without an outcome.
    pub(crate) fn lose(&self, id: &str) -> Option<Who> {
        let mut kept = self.kept();
        kept.at(id, RequestState::Running)?;
        kept.to(id, RequestState::OutcomeUnknown)
    }

    /// A field of a done outcome that was declared as changing.
    pub(crate) fn update(&self, id: &str, name: &'static str, value: String) {
        let mut kept = self.kept();
        let Some(record) = kept.at(id, RequestState::Done).filter(|record| !record.hushed) else { return };
        let Some(outcome) = &mut record.outcome else { return };
        outcome.fields.retain(|(kept, _)| *kept != name);
        outcome.fields.push((name, value));
    }

    /// The record, if it is this session's.
    pub(crate) fn snapshot(&self, session: &str, id: &str) -> Option<Snapshot> {
        let kept = self.kept();
        let record = kept.records.get(id).filter(|record| record.who.session == session)?;
        Some(Snapshot {
            state: record.state,
            progress: record.progress.clone(),
            outcome: record.outcome.clone(),
            edited: record.edited.clone(),
        })
    }

    /// The agent was told the end.
    pub(crate) fn told(&self, id: &str) {
        if let Some(record) = self.kept().records.get_mut(id) {
            record.told = true;
        }
    }

    /// The vault locked.
    pub(crate) fn lock(&self) {
        self.kept().records.values_mut().for_each(Record::hush);
    }

    pub(crate) fn end_session(&self, session: &str) {
        self.kept().records.retain(|_, record| {
            let keep = record.who.session != session;
            if !keep {
                record.wake();
            }
            keep
        });
    }

    /// Ready once the request has finished, or is gone, or a newer wait took over. The wait of an
    /// earlier call of this request ends now.
    pub(crate) fn wait(self: &Arc<Self>, id: &str) -> Wait {
        let mut wait = 0;
        if let Some(record) = self.kept().records.get_mut(id) {
            record.wait += 1;
            wait = record.wait;
            record.wake();
        }
        Wait { requests: Arc::clone(self), id: id.to_string(), wait }
    }
}

/// The wait for the end of one request. It runs nothing and holds no time: its caller bounds it.
pub struct Wait {
    requests: Arc<Requests>,
    id: String,
    wait: u64,
}

impl Future for Wait {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let mut kept = self.requests.kept();
        match kept.records.get_mut(&self.id) {
            Some(record) if record.wait == self.wait && !record.state.finished() => {
                record.waker = Some(context.waker().clone());
                Poll::Pending
            }
            _ => Poll::Ready(()),
        }
    }
}
