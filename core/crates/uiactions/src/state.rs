//! What the service remembers: the two rate windows, the mutes and the item each session last
//! opened on a screen. Ended sessions are swept when a map grows.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, SystemTime};

use crate::{MUTE_DURATION, OPENED_MEMORY, RATE_WINDOW, SESSION_LIMIT, WORKSPACE_LIMIT};

/// Past this size a map is swept of what has expired.
const SWEEP_ABOVE: usize = 256;

type Pair = (String, String);

#[derive(Default)]
pub(crate) struct State {
    sessions: HashMap<String, VecDeque<SystemTime>>,
    workspaces: HashMap<String, VecDeque<SystemTime>>,
    mutes: HashMap<Pair, SystemTime>,
    opened: HashMap<Pair, (String, SystemTime)>,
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

    pub(crate) fn mute(&mut self, now: SystemTime, session: &str, screen: &str) {
        self.mutes.insert((session.to_string(), screen.to_string()), now + MUTE_DURATION);
        if self.mutes.len() > SWEEP_ABOVE {
            self.mutes.retain(|_, until| *until > now);
        }
    }

    pub(crate) fn muted(&self, now: SystemTime, session: &str, screen: &str) -> bool {
        self.mutes.get(&(session.to_string(), screen.to_string())).is_some_and(|until| *until > now)
    }

    /// The item of this session's last open of the screen; an empty one forgets it.
    pub(crate) fn remember(&mut self, now: SystemTime, session: &str, screen: &str, item: &str) {
        let key = (session.to_string(), screen.to_string());
        if item.is_empty() {
            self.opened.remove(&key);
            return;
        }
        self.opened.insert(key, (item.to_string(), now));
        if self.opened.len() > SWEEP_ABOVE {
            self.opened.retain(|_, (_, at)| age(now, *at) < OPENED_MEMORY);
        }
    }

    pub(crate) fn last_opened(&self, now: SystemTime, session: &str, screen: &str) -> String {
        let opened = self.opened.get(&(session.to_string(), screen.to_string()));
        opened.filter(|(_, at)| age(now, *at) < OPENED_MEMORY).map(|(item, _)| item.clone()).unwrap_or_default()
    }
}
