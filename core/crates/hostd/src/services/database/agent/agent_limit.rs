//! Sliding-window rate limiter shared across every `fugue_db_*` tool (30 calls per minute).
//!
//! Keyed by the session's `team_id` when present, else `session_id`, on an injected [`Clock`],
//! with bounded memory.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;

/// Maximum `fugue_db_*` calls allowed inside [`RATE_WINDOW`].
pub(crate) const RATE_LIMIT: usize = 30;
/// Sliding window duration (60 seconds).
pub(crate) const RATE_WINDOW: Duration = Duration::from_secs(60);
/// Key count at which idle entries are swept.
const SWEEP_AT: usize = 1024;
/// Hard upper bound on tracked keys.
const MAX_KEYS: usize = 4096;

pub(crate) struct AgentCallLimiter {
    clock: Arc<dyn Clock>,
    calls: Mutex<HashMap<String, VecDeque<SystemTime>>>,
}

impl AgentCallLimiter {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock, calls: Mutex::new(HashMap::new()) }
    }

    /// Counts one call for `key`. Returns `Ok(())` when admitted or `Err(retry_after)` when the
    /// key has already reached [`RATE_LIMIT`] within [`RATE_WINDOW`].
    pub(crate) fn allow(&self, key: &str) -> Result<(), Duration> {
        let now = self.clock.now();
        let cutoff = now.checked_sub(RATE_WINDOW).unwrap_or(SystemTime::UNIX_EPOCH);
        let mut map = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        if map.len() >= SWEEP_AT {
            sweep(&mut map, cutoff);
        }
        if !map.contains_key(key) && map.len() >= MAX_KEYS {
            if let Some(oldest_key) =
                map.iter().min_by_key(|(_, q)| q.back().copied().unwrap_or(SystemTime::UNIX_EPOCH)).map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
        let window = map.entry(key.to_owned()).or_default();
        while window.front().is_some_and(|&t| t <= cutoff) {
            window.pop_front();
        }
        if window.len() >= RATE_LIMIT {
            let retry = window.front().and_then(|&t| (t + RATE_WINDOW).duration_since(now).ok()).unwrap_or(Duration::from_secs(1));
            return Err(retry);
        }
        window.push_back(now);
        Ok(())
    }
}

fn sweep(map: &mut HashMap<String, VecDeque<SystemTime>>, cutoff: SystemTime) {
    map.retain(|_, window| {
        while window.front().is_some_and(|&t| t <= cutoff) {
            window.pop_front();
        }
        !window.is_empty()
    });
}
