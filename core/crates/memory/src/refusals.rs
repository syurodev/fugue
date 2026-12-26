//! Writes a host refused before they reached the store, counted against the hourly limit of their
//! session like writes. Kept in memory: a restart of the host forgets them.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The most kept of one session: past the hourly limit one more changes nothing.
const KEPT: usize = 64;
const HOUR_MILLIS: i64 = 3_600_000;

/// The times of the refusals of the last hour, by session.
#[derive(Default)]
pub(crate) struct Refusals(Mutex<HashMap<String, VecDeque<i64>>>);

impl Refusals {
    fn sessions(&self) -> MutexGuard<'_, HashMap<String, VecDeque<i64>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn note(&self, session_id: &str, now: i64) {
        let mut sessions = self.sessions();
        // A session whose refusals are all old is forgotten here.
        sessions.retain(|_, at| at.back().is_some_and(|last| *last >= now - HOUR_MILLIS));
        let at = sessions.entry(session_id.to_owned()).or_default();
        at.push_back(now);
        if at.len() > KEPT {
            at.pop_front();
        }
    }

    pub(crate) fn since(&self, session_id: &str, from: i64) -> u64 {
        self.sessions().get(session_id).map_or(0, |at| at.iter().filter(|at| **at >= from).count() as u64)
    }
}
