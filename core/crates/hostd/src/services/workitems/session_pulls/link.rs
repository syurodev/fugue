//! Which requests a session created: from each call as it is committed, and once from the calls
//! stored before. What a call may have created is read by `created`; whether it did is decided by
//! `decide`.

use std::collections::HashSet;
use std::future::Future;
use std::sync::atomic::Ordering;
use std::time::Duration;

use fugue_vault::{Snapshot, State};

use super::super::created::{candidates, TOOLS};
use super::{held, Call, Shared, Waiting};
use crate::services::transcript::Shell;

/// The sessions of one page of the pass.
const SESSIONS: usize = 50;
/// The calls of one page, and the most of one session that the pass reads, the newest first.
const PAGE: usize = 100;
const MAX_CALLS: usize = 2000;
/// The pass rests this long after each session and each [`RUN`] calls, so that the one thread of
/// the store serves the others.
const PACE: Duration = Duration::from_millis(50);
const RUN: usize = 25;
/// So many sessions that could not be read, one after the other, end the pass: the store is then
/// taken to be broken.
const FAILURES: usize = 5;
/// The most sessions whose undecided requests are put in line for `gh` after an unlock; the others
/// are decided when their cards open, or after a later one.
const DECIDE: usize = 10;

/// What one call may have created, with when it was stored and when its result was.
struct Noted {
    pulls: Vec<(String, i64)>,
    started_at: String,
    ended_at: String,
}

/// A missed session while it is read: taken out, so that a call missed meanwhile stays, and put
/// back unless it was read, also when the pass is stopped in the middle.
struct Taken<'a> {
    waiting: &'a Waiting,
    session: &'a str,
    read: bool,
}

impl<'a> Taken<'a> {
    fn new(waiting: &'a Waiting, session: &'a str) -> Self {
        held(&waiting.missed).sessions.remove(session);
        Self { waiting, session, read: false }
    }
}

impl<'a> Taken<'a> {
    /// A call out of the queue: its session is missed unless the call is read to its end, also when
    /// the task is stopped in the middle.
    fn in_hand(waiting: &'a Waiting, session: &'a str) -> Self {
        Self { waiting, session, read: false }
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        if !self.read {
            self.waiting.miss(self.session);
        }
    }
}

impl Waiting {
    /// Reads a missed session with `read`, which says whether it read it to its end.
    async fn take_up(&self, session: &str, read: impl Future<Output = bool>) {
        let mut taken = Taken::new(self, session);
        taken.read = read.await;
    }
}

impl Shared {
    pub(super) async fn call(&self, call: Call) {
        let pulls = candidates(&call.tool, &call.input, &call.output);
        if pulls.is_empty() {
            return;
        }
        let mut in_hand = Taken::in_hand(&self.waiting, &call.session);
        let under = self.vault.snapshot();
        let row = match self.records().stored_item(&call.session, &call.item).await {
            Ok(row) => row,
            Err(err) => {
                return self.warn("read when a call ran", err.code());
            }
        };
        let noted = Noted { pulls, started_at: row.created_at, ended_at: row.updated_at };
        let added = self.note(&call.session, vec![noted], &under).await;
        in_hand.read = added.is_some();
        if added.is_some_and(|added| added > 0) {
            self.schedule(&call.session, false);
        }
    }

    /// Writes what `session` may have created and answers how much of it is new. `None` when it
    /// was not written: the vault locked since `under`, taken before what was noted was read, or the
    /// store did not take it.
    async fn note(&self, session: &str, noted: Vec<Noted>, under: &Snapshot) -> Option<usize> {
        if noted.is_empty() {
            return Some(0);
        }
        let mask = self.transcripts.mask();
        if !self.open(under) || mask.ready().await.is_err() {
            return None;
        }
        let mut added = 0;
        for Noted { mut pulls, started_at, ended_at } in noted {
            // A name the masker would change holds a protected value, and is not written.
            pulls.retain(|(repo, _)| mask.redact(repo) == repo.as_str());
            // A lock while it looked leaves the mask without values.
            if !self.open(under) {
                return None;
            }
            match self.records().add_candidates(under, session, pulls, started_at, ended_at).await {
                Ok(new) => added += new,
                Err(err) => {
                    self.warn("note a request", err.code());
                    return None;
                }
            }
        }
        Some(added)
    }

    /// Looks through the sessions stored before, each once, whenever the vault is unlocked.
    pub(super) async fn pass(&self) {
        let mut changes = self.vault.observe();
        match self.records().session_horizon().await {
            Ok(horizon) => self.horizon.store(horizon, Ordering::Release),
            Err(err) => self.warn("find the newest session", err.code()),
        }
        loop {
            let seen = self.vault.snapshot();
            if seen.state == State::Unlocked {
                self.look_through().await;
                self.decide_noted().await;
            }
            #[cfg(test)]
            self.waiting.passed.store(seen.revision, Ordering::Release);
            if !changes.changed().await {
                return;
            }
        }
    }

    /// Puts some of the sessions with something undecided in line for `gh`, which takes them one
    /// at a time.
    async fn decide_noted(&self) {
        if !self.gh.found() {
            return;
        }
        match self.records().candidate_sessions(DECIDE).await {
            Ok(sessions) => sessions.iter().for_each(|session| self.schedule(session, false)),
            Err(err) => self.warn("list what is not decided", err.code()),
        }
    }

    /// Marks the sessions started after this host as looked through, but for those of which a
    /// call was missed.
    pub(super) async fn mark_watched(&self) {
        let missed = {
            let missed = held(&self.waiting.missed);
            if missed.overflowed {
                return;
            }
            missed.sessions.iter().cloned().collect()
        };
        if let Err(err) = self.records().mark_scanned_above(self.horizon.load(Ordering::Acquire), missed).await {
            self.warn("mark the watched sessions", err.code());
        }
    }

    /// Takes back the mark of each session of which a call was missed: what is remembered of
    /// them ends with this host.
    pub(super) async fn unmark_missed(&self) {
        let missed = held(&self.waiting.missed).sessions.iter().cloned().collect();
        if let Err(err) = self.records().unmark_scanned(missed).await {
            self.warn("unmark the missed sessions", err.code());
        }
    }

    /// A session that cannot be read is left unmarked for the next unlock, and the pass goes on.
    async fn look_through(&self) {
        self.mark_watched().await;
        let missed: Vec<String> = held(&self.waiting.missed).sessions.iter().cloned().collect();
        for session in missed {
            self.waiting.take_up(&session, self.scan(&session)).await;
        }
        let (mut skipped, mut failures) = (HashSet::new(), 0);
        loop {
            let mut sessions = match self.records().unscanned_sessions(SESSIONS + skipped.len()).await {
                Ok(sessions) => sessions,
                Err(err) => return self.warn("list the sessions", err.code()),
            };
            sessions.retain(|session| !skipped.contains(session));
            if sessions.is_empty() {
                return;
            }
            for session in sessions {
                if self.scan(&session).await {
                    failures = 0;
                } else {
                    failures += 1;
                    skipped.insert(session);
                    if failures >= FAILURES || self.vault.snapshot().state != State::Unlocked {
                        return;
                    }
                }
            }
        }
    }

    /// Looks at one session and marks it. False when it was not read to its end.
    async fn scan(&self, session: &str) -> bool {
        // Not ahead of what `gh` has waiting, so that no session's read is turned away.
        self.waiting.reads.room().await;
        let looked = self.look(session).await;
        tokio::time::sleep(PACE).await;
        if !looked {
            return false;
        }
        match self.records().mark_scanned(session).await {
            Ok(()) => true,
            Err(err) => {
                self.warn("mark a session", err.code());
                false
            }
        }
    }

    /// False when the session could not be read to its end.
    async fn look(&self, session: &str) -> bool {
        let under = self.vault.snapshot();
        let (mut before, mut read) = (i64::MAX, 0);
        let mut found = Vec::new();
        while read < MAX_CALLS {
            let calls = match self.records().succeeded_calls(session, TOOLS, before, PAGE).await {
                Ok(calls) => calls,
                Err(err) => {
                    self.warn("list the calls", err.code());
                    return false;
                }
            };
            let Some(&(_, last)) = calls.last() else { break };
            before = last;
            for (item, _) in calls {
                read += 1;
                if read % RUN == 0 {
                    tokio::time::sleep(PACE).await;
                }
                match self.transcripts.shell_call(session, &item).await {
                    Ok(Shell::Call(call)) => {
                        let pulls = candidates(&call.tool, &call.input, &call.output);
                        if !pulls.is_empty() {
                            found.push(Noted { pulls, started_at: call.started_at, ended_at: call.ended_at });
                        }
                    }
                    // Locked meanwhile.
                    Ok(Shell::Locked) => return false,
                    // One item that does not decode does not hold the others back.
                    Ok(Shell::Broken(err)) => self.warn("decode a call", err.code()),
                    Err(err) => {
                        self.warn("read a call", err.code());
                        return false;
                    }
                }
            }
        }
        // In the order they were made: the first call to print an address is the one that may have
        // created it.
        found.reverse();
        self.note(session, found, &under).await.is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::future::pending;

    use super::*;

    fn missed(waiting: &Waiting) -> bool {
        held(&waiting.missed).sessions.contains("s")
    }

    #[tokio::test]
    async fn a_call_missed_during_the_read_of_its_session_stays_missed() {
        let waiting = Waiting::new();
        waiting.miss("s");
        waiting.take_up("s", async { true }).await;
        assert!(!missed(&waiting), "read, so no longer missed");
        waiting.miss("s");
        let read = async {
            waiting.miss("s");
            true
        };
        waiting.take_up("s", read).await;
        assert!(missed(&waiting));
    }

    #[tokio::test]
    async fn a_read_stopped_in_the_middle_or_failed_leaves_the_session_missed() {
        let waiting = Waiting::new();
        waiting.miss("s");
        let stopped = waiting.take_up("s", pending());
        tokio::select! {
            biased;
            () = stopped => unreachable!("it never ends"),
            () = async {} => {}
        }
        assert!(missed(&waiting));
        waiting.take_up("s", async { false }).await;
        assert!(missed(&waiting));
    }
}
