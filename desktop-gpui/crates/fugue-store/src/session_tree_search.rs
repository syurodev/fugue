//! What Quick Open finds among the sessions no list holds (FUG-692): the host is asked with the typed text, by the
//! read the sidebar's filter uses, one round at a time as the filter's are. What it answers is kept apart from the
//! sidebar's trees. Pure: no GPUI.

use std::collections::HashMap;

use fugue_hostlink::{RpcFailure, SessionTree, TreeRequest};

use crate::session_tree_model::{Read, TreeState};

#[derive(Default)]
pub(crate) struct Search {
    text: String,
    /// The text of the last round sent.
    asked: String,
    /// Reads sent and not yet answered.
    pending: usize,
    /// The round ended behind what is typed and waits `SETTLE` before the next one.
    settling: bool,
    /// By workspace: the number of the newest answer and what it listed.
    found: HashMap<String, (u64, SessionTree)>,
}

impl TreeState {
    /// The text of Quick Open; empty when it is closed, which forgets what was found.
    pub fn set_search(&mut self, text: &str) -> Vec<Read> {
        let text = text.trim();
        if text == self.search.text {
            return Vec::new();
        }
        self.search.text = text.to_owned();
        if text.is_empty() {
            self.search.asked.clear();
            self.search.found.clear();
            self.touch();
            return Vec::new();
        }
        // The demo has every session at once.
        if self.offline {
            self.touch();
            return Vec::new();
        }
        if self.search.pending > 0 || self.search.settling {
            return Vec::new();
        }
        self.search_round()
    }

    fn search_round(&mut self) -> Vec<Read> {
        let text = self.search.text.clone();
        let lower = text.to_lowercase();
        let reads: Vec<Read> = self
            .workspaces
            .iter()
            .map(|ws| {
                // A text that names the workspace finds all of its sessions, as the sidebar's filter does.
                let query = if ws.name.to_lowercase().contains(&lower) { String::new() } else { text.clone() };
                Read::Search(TreeRequest { workspace_id: ws.id.clone(), query, filtering: true, ..TreeRequest::default() })
            })
            .collect();
        self.search.pending += reads.len();
        self.search.asked = text;
        reads
    }

    /// One workspace answered a search; an older answer than the one kept is dropped. True when a settle wait must
    /// start, after which `search_settled` asks for what was typed meanwhile.
    pub fn on_search(&mut self, seq: u64, workspace_id: &str, result: Result<SessionTree, RpcFailure>) -> bool {
        self.search.pending = self.search.pending.saturating_sub(1);
        let wanted = !self.search.text.is_empty();
        let newer = self.search.found.get(workspace_id).is_none_or(|(kept, _)| seq > *kept);
        if let (true, true, Ok(tree)) = (wanted, newer, result) {
            self.search.found.insert(workspace_id.to_owned(), (seq, tree));
            self.touch();
        }
        let behind = self.search.pending == 0 && wanted && self.search.text != self.search.asked && !self.search.settling;
        self.search.settling |= behind;
        behind
    }

    pub fn search_settled(&mut self) -> Vec<Read> {
        self.search.settling = false;
        if self.search.pending > 0 || self.search.text.is_empty() || self.search.text == self.search.asked {
            return Vec::new();
        }
        self.search_round()
    }

    /// Nothing sent before a new connection answers: the next change of the text asks again.
    pub(crate) fn search_reconnected(&mut self) {
        self.search.pending = 0;
        self.search.settling = false;
        self.search.asked.clear();
    }

    /// What the search found in this workspace, whether or not it is listed; the demo holds it all in its tree.
    pub(crate) fn searched<'a>(&'a self, workspace_id: &str, tree: Option<&'a SessionTree>) -> Option<&'a SessionTree> {
        if self.search.text.is_empty() {
            return None;
        }
        if self.offline {
            return tree;
        }
        self.search.found.get(workspace_id).map(|(_, found)| found)
    }
}

#[cfg(test)]
#[path = "session_tree_search_tests.rs"]
mod tests;
