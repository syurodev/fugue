//! The newest command list each vendor, workspace and root reported, kept in memory only, so that
//! a draft pane can show it before a session of its own exists. The least recently used entry
//! goes first.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use fugue_vendor_contract::SlashCommand;

/// One list per vendor, workspace and root.
const LIMIT: usize = 64;

#[derive(PartialEq, Eq)]
struct Key {
    vendor: String,
    workspace: String,
    root: String,
}

struct Entry {
    key: Key,
    list: Vec<SlashCommand>,
    revision: u64,
}

#[derive(Default)]
struct State {
    /// From the least to the most recently used.
    entries: VecDeque<Entry>,
    /// It only rises.
    revision: u64,
}

#[derive(Default)]
pub(in super::super) struct Seen {
    state: Mutex<State>,
}

impl Seen {
    /// Says whether another list was remembered in its place until now.
    pub(in super::super) fn put(&self, vendor: &str, workspace: &str, root: &str, list: Vec<SlashCommand>) -> bool {
        let key = Key { vendor: vendor.to_owned(), workspace: workspace.to_owned(), root: root.to_owned() };
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let at = state.entries.iter().position(|entry| entry.key == key);
        let old = at.and_then(|at| state.entries.remove(at));
        let replaced = old.as_ref().is_some_and(|old| old.list != list);
        if state.entries.len() >= LIMIT {
            state.entries.pop_front();
        }
        // The same list again keeps its revision: nothing moved for a reader.
        let revision = match old.filter(|_| !replaced) {
            Some(old) => old.revision,
            None => {
                state.revision += 1;
                state.revision
            }
        };
        state.entries.push_back(Entry { key, list, revision });
        replaced
    }

    /// The list and the revision it was recorded at.
    pub(super) fn get(&self, vendor: &str, workspace: &str, root: &str) -> Option<(Vec<SlashCommand>, u64)> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let at = state.entries.iter().position(|e| e.key.vendor == vendor && e.key.workspace == workspace && e.key.root == root)?;
        let entry = state.entries.remove(at)?;
        let found = (entry.list.clone(), entry.revision);
        state.entries.push_back(entry);
        Some(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(name: &str) -> Vec<SlashCommand> {
        vec![SlashCommand { name: name.to_owned(), description: String::new() }]
    }

    #[test]
    fn the_least_recently_used_list_goes_and_the_revision_only_rises() {
        let seen = Seen::default();
        for n in 0..LIMIT {
            seen.put("claude", &n.to_string(), "repo", list("a"));
        }
        // Read, so that it outlives the second oldest.
        assert_eq!(seen.get("claude", "0", "repo").map(|(_, at)| at), Some(1));
        seen.put("claude", "new", "repo", list("b"));
        assert!(seen.get("claude", "1", "repo").is_none());
        assert!(seen.get("claude", "0", "repo").is_some());
        seen.put("claude", "0", "repo", list("c"));
        assert_eq!(seen.get("claude", "0", "repo"), Some((list("c"), u64::try_from(LIMIT).unwrap() + 2)));
        assert!(seen.get("claude", "0", "other").is_none());
    }
}
