//! The sessions the whole app follows (FUG-430): the union of what every window shows, capped at `MAX_FOLLOWED` for the app.
//! Each window reports its own set; a set that would push the union over the cap is refused whole and nothing changes. A
//! session shown in two windows is one entry (one pane, one subscription) and stays while any window shows it.

use fugue_hostlink::{FollowRefused, MAX_FOLLOWED};

/// The key of a window in the union: the id of its window state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowKey(u64);

impl WindowKey {
    pub(crate) const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub(crate) const fn raw(self) -> u64 {
        self.0
    }
}

#[derive(Default)]
pub(crate) struct ShownUnion {
    /// Each window's last accepted set, in the order windows first reported.
    windows: Vec<(WindowKey, Vec<String>)>,
    /// Each window's sessions of subagent runs: followed while there is room.
    runs: Vec<(WindowKey, Vec<String>)>,
}

/// The ids without empty ones and without repeats, in the order given.
fn distinct(ids: &[String]) -> Vec<String> {
    let mut set: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        if !id.is_empty() && !set.contains(id) {
            set.push(id.clone());
        }
    }
    set
}

fn merged<'a>(sets: impl Iterator<Item = &'a Vec<String>>) -> Vec<String> {
    let mut union: Vec<String> = Vec::new();
    for id in sets.flatten() {
        if !union.contains(id) {
            union.push(id.clone());
        }
    }
    union
}

impl ShownUnion {
    /// The sessions shown anywhere, once each, in the order they were first shown.
    pub(crate) fn union(&self) -> Vec<String> {
        let mut union = merged(self.windows.iter().map(|(_, set)| set));
        for id in merged(self.runs.iter().map(|(_, set)| set)) {
            if union.len() < MAX_FOLLOWED && !union.contains(&id) {
                union.push(id);
            }
        }
        union
    }

    pub(crate) fn runs(&self, window: WindowKey) -> Vec<String> {
        self.runs.iter().find(|(key, _)| *key == window).map(|(_, set)| set.clone()).unwrap_or_default()
    }

    /// True when a window other than `window` shows `id`.
    pub(crate) fn shown_beyond(&self, window: WindowKey, id: &str) -> bool {
        self.windows.iter().any(|(key, set)| *key != window && set.iter().any(|shown| shown == id))
    }

    /// How many windows show `id`.
    #[cfg(test)]
    pub(crate) fn holders(&self, id: &str) -> usize {
        self.windows.iter().filter(|(_, set)| set.iter().any(|shown| shown == id)).count()
    }

    /// The set one window shows.
    #[cfg(test)]
    pub(crate) fn of(&self, window: WindowKey) -> &[String] {
        self.windows.iter().find(|(key, _)| *key == window).map_or(&[], |(_, set)| set.as_slice())
    }

    /// Takes `ids` as what `window` shows. Refused whole, with nothing changed, when the union with the other windows'
    /// sets would exceed `MAX_FOLLOWED`.
    pub(crate) fn set(&mut self, window: WindowKey, ids: &[String], runs: &[String]) -> Result<(), FollowRefused> {
        let wanted = distinct(ids);
        let others = self.windows.iter().filter(|(key, _)| *key != window).map(|(_, set)| set);
        let union = merged(others.chain(std::iter::once(&wanted)));
        if union.len() > MAX_FOLLOWED {
            return Err(FollowRefused { requested: union.len(), max: MAX_FOLLOWED });
        }
        match self.windows.iter_mut().find(|(key, _)| *key == window) {
            Some((_, set)) => *set = wanted,
            None => self.windows.push((window, wanted)),
        }
        self.runs.retain(|(key, _)| *key != window);
        self.runs.push((window, distinct(runs)));
        Ok(())
    }

    /// The window is gone: what only it showed is no longer shown.
    pub(crate) fn release(&mut self, window: WindowKey) {
        self.windows.retain(|(key, _)| *key != window);
        self.runs.retain(|(key, _)| *key != window);
    }
}

#[cfg(test)]
#[path = "shown_union_tests.rs"]
mod tests;
