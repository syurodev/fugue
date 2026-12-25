//! The table of subagent runs and what they own, bounded by count and by bytes.

use std::collections::{HashMap, HashSet};

use fugue_transcript::Item;

use crate::limits::{MAX_CHILDREN, MAX_RESUMABLE, MAX_RESUMABLE_BYTES, MAX_TRACKED_ITEMS};
use crate::tracked::Recent;

#[derive(Default)]
pub(super) struct Run {
    pub(super) background: bool,
    pub(super) done: bool,
    /// The vendor duration at the last progress revision.
    pub(super) mark: Option<i64>,
    /// The nested tool calls the run owns.
    pub(super) children: HashSet<String>,
    /// The SendMessage id a resumed run reports under.
    pub(super) alias: String,
    /// What the runs before a resume had counted: the CLI counts each run from zero.
    pub(super) base_steps: i64,
    pub(super) base_duration: i64,
}

pub(super) struct Subagents {
    pub(super) runs: HashMap<String, Run>,
    /// Nested subagent tool_use id to the subagent that owns it.
    pub(super) parents: HashMap<String, String>,
    pub(super) alias: HashMap<String, String>,
    pub(super) events: HashMap<String, u64>,
    pub(super) resumable: Recent<Item>,
    /// The nested calls of all runs together.
    owned: usize,
}

impl Default for Subagents {
    fn default() -> Self {
        Self {
            runs: HashMap::new(),
            parents: HashMap::new(),
            alias: HashMap::new(),
            events: HashMap::new(),
            resumable: Recent::with_budget(MAX_RESUMABLE, MAX_RESUMABLE_BYTES),
            owned: 0,
        }
    }
}

impl Subagents {
    pub(super) fn register(&mut self, id: &str, background: bool) {
        if self.runs.len() < MAX_TRACKED_ITEMS {
            if let Some(old) = self.runs.insert(id.to_owned(), Run { background, ..Run::default() }) {
                self.owned -= old.children.len();
            }
        }
    }

    pub(super) fn counts(&self) -> [usize; 3] {
        [self.runs.len(), self.parents.len(), self.events.len()]
    }

    pub(super) fn background(&self) -> u64 {
        self.runs.values().filter(|r| r.background && !r.done).count() as u64
    }

    pub(super) fn original<'a>(&'a self, id: &'a str) -> &'a str {
        self.alias.get(id).map_or(id, String::as_str)
    }

    pub(super) fn parent(&self, id: &str) -> Option<&str> {
        self.parents.get(id).map(String::as_str)
    }

    pub(super) fn set_parent(&mut self, child: &str, parent: &str) {
        if self.parents.len() < MAX_TRACKED_ITEMS {
            self.parents.insert(child.to_owned(), parent.to_owned());
        }
    }

    pub(super) fn adopt(&mut self, parent: &str, child: &str) {
        if self.owned >= MAX_CHILDREN {
            return;
        }
        if let Some(run) = self.runs.get_mut(parent) {
            if run.children.insert(child.to_owned()) {
                self.owned += 1;
            }
        }
    }

    pub(super) fn disown(&mut self, parent: &str, child: &str) {
        if self.runs.get_mut(parent).is_some_and(|run| run.children.remove(child)) {
            self.owned -= 1;
        }
    }

    /// Removes a run with what it owned.
    pub(super) fn remove(&mut self, id: &str) -> Option<Run> {
        let run = self.runs.remove(id)?;
        self.owned -= run.children.len();
        Some(run)
    }

    #[cfg(test)]
    pub(super) fn owned(&self) -> usize {
        self.owned
    }

    #[cfg(test)]
    pub(super) fn resumable_bytes(&self) -> usize {
        self.resumable.bytes()
    }

    pub(super) fn count_event(&mut self, parent: &str) -> u64 {
        let count = self.events.entry(parent.to_owned()).or_insert(0);
        *count += 1;
        *count
    }

    pub(super) fn clear_events(&mut self) {
        self.events.clear();
    }

    pub(super) fn forget_links(&mut self) {
        self.parents.clear();
    }
}
