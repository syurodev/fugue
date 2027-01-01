//! What the service remembers: the two rate windows, the mutes, and what each session opened.
//! What has run out is swept when a map grows.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, SystemTime};

use crate::value::Target;
use crate::{MUTE_DURATION, OPENED_WINDOW, RATE_WINDOW, SESSION_LIMIT, WORKSPACE_LIMIT};

/// Past this size a map is swept of what has expired.
const SWEEP_ABOVE: usize = 256;

/// One screen and target of one session.
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct Shown {
    session: String,
    screen: &'static str,
    target: Target,
}

impl Shown {
    pub(crate) fn new(session: &str, screen: &'static str, target: Target) -> Self {
        Self { session: session.to_string(), screen, target }
    }
}

#[derive(Default)]
pub(crate) struct State {
    sessions: HashMap<String, VecDeque<SystemTime>>,
    workspaces: HashMap<String, VecDeque<SystemTime>>,
    /// Until when.
    mutes: HashMap<Shown, SystemTime>,
    /// When.
    opened: HashMap<Shown, SystemTime>,
}

fn age(now: SystemTime, since: SystemTime) -> Duration {
    now.duration_since(since).unwrap_or_default()
}

fn trim(stamps: &mut VecDeque<SystemTime>, now: SystemTime) {
    while stamps.front().is_some_and(|at| age(now, *at) >= RATE_WINDOW) {
        stamps.pop_front();
    }
}

impl State {
    /// Counts one request against the session and the workspace, or says how long to wait. A
    /// refused request is not counted again, so a flood ends with its window.
    pub(crate) fn admit(&mut self, now: SystemTime, session: &str, workspace: &str) -> Result<(), Duration> {
        let limits = [(&mut self.sessions, session, SESSION_LIMIT), (&mut self.workspaces, workspace, WORKSPACE_LIMIT)];
        for (map, key, limit) in limits {
            if let Some(stamps) = map.get_mut(key) {
                trim(stamps, now);
                if let Some(first) = stamps.front().filter(|_| stamps.len() >= limit) {
                    return Err(RATE_WINDOW.saturating_sub(age(now, *first)));
                }
            }
        }
        self.sessions.entry(session.to_string()).or_default().push_back(now);
        self.workspaces.entry(workspace.to_string()).or_default().push_back(now);
        for map in [&mut self.sessions, &mut self.workspaces] {
            if map.len() > SWEEP_ABOVE {
                map.retain(|_, stamps| {
                    trim(stamps, now);
                    !stamps.is_empty()
                });
            }
        }
        Ok(())
    }

    /// The entries of each map.
    #[cfg(test)]
    pub(crate) fn sizes(&self) -> [usize; 4] {
        [self.sessions.len(), self.workspaces.len(), self.mutes.len(), self.opened.len()]
    }

    pub(crate) fn mute(&mut self, now: SystemTime, shown: Shown) {
        self.mutes.insert(shown, now + MUTE_DURATION);
        if self.mutes.len() > SWEEP_ABOVE {
            self.mutes.retain(|_, until| *until > now);
        }
    }

    pub(crate) fn muted(&self, now: SystemTime, shown: &Shown) -> bool {
        self.mutes.get(shown).is_some_and(|until| *until > now)
    }

    pub(crate) fn remember(&mut self, now: SystemTime, shown: Shown) {
        self.opened.insert(shown, now);
        if self.opened.len() > SWEEP_ABOVE {
            self.opened.retain(|_, at| age(now, *at) < OPENED_WINDOW);
        }
    }

    pub(crate) fn opened(&self, now: SystemTime, shown: &Shown) -> bool {
        self.opened.get(shown).is_some_and(|at| age(now, *at) < OPENED_WINDOW)
    }
}
