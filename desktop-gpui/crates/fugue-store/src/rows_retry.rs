//! The first read of a transcript that a slow or busy host did not answer is made again by itself, a few times with
//! growing pauses, and the list says it is loading meanwhile. Pure state: the store starts the pause. After the last
//! one the failure shows with its Retry. A later read is not repeated here: the rows stay on screen and the next event
//! reads again.

use std::time::Duration;

use super::{fresh_tag, Phase, Read, RowsState, Step};

/// The pause before each read made without the user; their number bounds those reads.
const PAUSES: [Duration; 3] = [Duration::from_millis(500), Duration::from_secs(1), Duration::from_secs(2)];

/// A pause the store must wait out before it tells [`RowsState::retry_due`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pause {
    pub tag: u64,
    pub after: Duration,
}

#[derive(Default)]
pub(super) struct FirstRead {
    tries: usize,
    /// The pause under way.
    waiting: Option<u64>,
    /// The vault is locked: no pause is started.
    locked: bool,
    /// A repeat the lock stopped; the unlock makes it.
    stopped: bool,
}

impl FirstRead {
    /// What another session starts with: the vault stays as it is.
    pub(super) fn for_another(&self) -> Self {
        Self { locked: self.locked, ..Self::default() }
    }

    /// No tail read may go out before its time.
    pub(super) fn holds(&self) -> bool {
        self.waiting.is_some() || self.stopped
    }
}

impl RowsState {
    /// The first read failed with `code`. True when it is to be made again, so the list is still loading.
    pub(super) fn repeats_first_read(&mut self, code: &str, step: &mut Step) -> bool {
        let Some(&after) = PAUSES.get(self.first.tries).filter(|_| crate::failure_codes::is_transient(code)) else { return false };
        // Whatever asked for the tail meanwhile is answered by the repeat.
        self.want_tail = false;
        if self.first.locked {
            self.first.stopped = true;
        } else {
            let tag = fresh_tag();
            self.first.tries += 1;
            self.first.waiting = Some(tag);
            step.pause = Some(Pause { tag, after });
        }
        true
    }

    /// The pause `tag` is over. One that another session, a lock or the user ended is not known here any more.
    pub fn retry_due(&mut self, tag: u64) -> Vec<Read> {
        if self.first.waiting != Some(tag) {
            return Vec::new();
        }
        self.first.waiting = None;
        self.want_tail = true;
        self.pump()
    }

    /// Asks for the newest window again after the first read failed.
    pub fn retry(&mut self) -> Vec<Read> {
        if self.phase() == Phase::Failed {
            self.phase = Some(Phase::Loading);
            self.want_tail = true;
            self.first.tries = 0;
        }
        self.pump()
    }

    /// The link came back: what failed while it was gone does not count, and a transcript not yet read is read now.
    /// A read on its way is answered all the same, and a lock still holds the repeat it stopped.
    pub fn reconnected(&mut self) -> Vec<Read> {
        self.first.tries = 0;
        if self.session.is_none() || self.phase() == Phase::Ready || self.first.stopped {
            return Vec::new();
        }
        self.first.waiting = None;
        if self.inflight.is_some() {
            return Vec::new();
        }
        self.phase = Some(Phase::Loading);
        self.want_tail = true;
        self.pump()
    }

    /// A lock stops the repeats. True when an unlock has one of them to make now.
    pub(super) fn pause_for_vault(&mut self, locked: bool) -> bool {
        self.first.locked = locked;
        if locked {
            self.first.stopped |= self.first.waiting.take().is_some();
            return false;
        }
        let resumed = std::mem::take(&mut self.first.stopped);
        self.want_tail |= resumed;
        resumed
    }
}

#[cfg(test)]
#[path = "rows_retry_tests.rs"]
mod tests;
