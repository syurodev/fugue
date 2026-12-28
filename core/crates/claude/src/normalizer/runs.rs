//! The table of subagent runs and what they own, bounded by count and by bytes.

use std::collections::{HashMap, HashSet};

use fugue_transcript::Item;
use fugue_vendor_contract::Update;

use crate::limits::{safe_id, MAX_CHILDREN, MAX_RESUMABLE, MAX_RESUMABLE_BYTES, MAX_TRACKED_ITEMS};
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

/// A run as the CLI names it when it asks something: a subagent, or one nested in it.
pub(super) struct Agent {
    /// The tracked run that owns it.
    pub(super) owner: String,
    pub(super) description: String,
}

pub(super) struct Subagents {
    pub(super) runs: HashMap<String, Run>,
    /// The vendor's id of each run that may still ask.
    pub(super) agents: HashMap<String, Agent>,
    /// The agents that ended since the host was last told.
    pub(super) ended: Vec<String>,
    /// The agents known to have ended: they ask nothing until they are announced again.
    pub(super) gone: Recent<()>,
    /// Nested subagent tool_use id to the subagent that owns it.
    pub(super) parents: HashMap<String, String>,
    pub(super) alias: HashMap<String, String>,
    pub(super) events: HashMap<String, u64>,
    pub(super) resumable: Recent<Item>,
    /// Revisions of calls of a run that ended without their result, not yet told.
    pub(super) orphaned: Vec<Update>,
    /// The nested calls of all runs together.
    owned: usize,
}

impl Default for Subagents {
    fn default() -> Self {
        Self {
            runs: HashMap::new(),
            agents: HashMap::new(),
            ended: Vec::new(),
            gone: Recent::new(MAX_TRACKED_ITEMS),
            parents: HashMap::new(),
            alias: HashMap::new(),
            events: HashMap::new(),
            orphaned: Vec::new(),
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

    /// Lets the run `agent_id` ask, for as long as the run `owner` is tracked.
    pub(super) fn bind(&mut self, agent_id: &str, owner: &str, description: String) {
        if agent_id.is_empty() || !safe_id(agent_id) || self.agents.len() >= MAX_TRACKED_ITEMS {
            return;
        }
        self.agents.insert(agent_id.to_owned(), Agent { owner: owner.to_owned(), description });
    }

    pub(super) fn unbind(&mut self, agent_id: &str) {
        if agent_id.is_empty() || !safe_id(agent_id) {
            return;
        }
        self.gone.insert(agent_id, ());
        if self.agents.remove(agent_id).is_some() {
            self.ended.push(agent_id.to_owned());
        }
    }

    /// Removes a run with what it owned.
    pub(super) fn remove(&mut self, id: &str) -> Option<Run> {
        let run = self.runs.remove(id)?;
        self.owned -= run.children.len();
        let (ended, gone) = (&mut self.ended, &mut self.gone);
        self.agents.retain(|agent_id, agent| {
            let stays = agent.owner != id;
            if !stays {
                gone.insert(agent_id, ());
                ended.push(agent_id.clone());
            }
            stays
        });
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
