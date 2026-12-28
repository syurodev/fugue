//! Which items of a list that is on screen arrived just now, and so fade in (FUG-574), with no GPUI. An item is known
//! by its identity: one that was there when the list first showed, or that comes back into view by a fold, a filter or
//! a scroll, is not new. One fade is the transcript's (`row_motion.rs`); the items of a burst fade together.

use std::collections::HashMap;

use crate::row_motion::{Fade, RowEnter};
use crate::session_tree_model::TreeState;
use crate::transcript::now_ms;
use fugue_hostlink::TreeNode;

/// The most identities remembered. Past it the list is taken as it stands and nothing of that change fades.
pub const MAX_KNOWN: usize = 8192;

#[derive(Default)]
pub struct Arrivals {
    enter: RowEnter,
    shown: bool,
}

impl Arrivals {
    /// What the list holds now. `fresh` are the items that may be arrivals; `quiet` are never ones (history).
    pub fn observe<'a>(&mut self, fresh: &[&'a str], quiet: &[&'a str]) {
        self.observe_at(fresh, quiet, now_ms());
    }

    pub(crate) fn observe_at<'a>(&mut self, fresh: &[&'a str], quiet: &[&'a str], now: u64) {
        let incoming = fresh.len() + quiet.len();
        if !self.shown || self.enter.seen_len() + incoming > MAX_KNOWN {
            self.enter.baseline(fresh.iter().chain(quiet).copied());
            self.shown = true;
            return;
        }
        self.enter.quiet(quiet.iter().copied());
        self.enter.arrive_together(fresh.iter().copied(), now);
    }

    /// An item that fades no more, though it arrived a moment ago.
    pub(crate) fn settle(&mut self, key: &str) {
        self.enter.settle(key);
    }

    /// The list is gone: what it holds next is taken as it stands.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    pub(crate) fn enter_fade(&self, key: &str, now: u64) -> Option<Fade> {
        self.enter.fade(key, now, false)
    }

    /// The fade of `key` now, if it arrived a moment ago.
    pub fn fade(&self, key: &str, reduced_motion: bool) -> Option<Fade> {
        self.enter.fade(key, now_ms(), reduced_motion)
    }
}

/// The arrivals of the session tree. It reads the host's trees, not the rows drawn, so unfolding or scrolling shows
/// nothing new. A workspace's first answer, the closed sessions, what "Show more" brings and anything listed while
/// a filter is typed are history.
#[derive(Default)]
pub struct TreeArrivals {
    arrivals: Arrivals,
    rev: Option<u64>,
    /// Workspaces whose sessions have been listed once, with how many each hid.
    loaded: HashMap<String, u32>,
    filtered: bool,
}

impl TreeArrivals {
    pub fn observe(&mut self, tree: &TreeState) {
        self.observe_at(tree, now_ms());
    }

    pub(crate) fn observe_at(&mut self, tree: &TreeState, now: u64) {
        // The rows change far less often than the store notifies.
        if self.rev.replace(tree.rev()) == Some(tree.rev()) {
            return;
        }
        if !tree.listed() {
            *self = Self { rev: self.rev, ..Self::default() };
            return;
        }
        // The answers to a filter, and the first ones after it is cleared, move rows that were there before.
        let filtering = !tree.query().is_empty();
        let hush = std::mem::replace(&mut self.filtered, filtering) || filtering;
        let (mut fresh, mut quiet, mut closed) = (Vec::new(), Vec::new(), Vec::new());
        let mut loaded = HashMap::new();
        for ws in tree.workspaces() {
            fresh.push(ws.id.clone());
            let Some(listing) = &ws.tree else { continue };
            loaded.insert(ws.id.clone(), listing.remaining);
            let mut open = Vec::new();
            // A closed session is history. So is all of a list that hides fewer than before: an older one came out.
            listing.open.iter().for_each(|node| identities(node, &mut open, &mut closed));
            if self.loaded.get(&ws.id).is_some_and(|hidden| *hidden <= listing.remaining) {
                fresh.append(&mut open);
            } else {
                quiet.append(&mut open);
            }
        }
        if hush {
            quiet.append(&mut fresh);
        }
        self.loaded = loaded;
        // One that closed while it faded in stops fading.
        closed.iter().for_each(|id| self.arrivals.settle(id));
        quiet.append(&mut closed);
        let fresh: Vec<&str> = fresh.iter().map(String::as_str).collect();
        let quiet: Vec<&str> = quiet.iter().map(String::as_str).collect();
        self.arrivals.observe_at(&fresh, &quiet, now);
    }

    #[cfg(test)]
    pub(crate) fn fade_at(&self, identity: &str, now: u64) -> bool {
        self.arrivals.enter_fade(identity, now).is_some()
    }

    /// The fade of the row of this identity, if it arrived a moment ago.
    pub fn fade(&self, identity: &str, reduced_motion: bool) -> Option<Fade> {
        self.arrivals.fade(identity, reduced_motion)
    }
}

/// The identity of every row a node can draw, the same ones `Row::identity` gives: the closed ones apart.
fn identities(node: &TreeNode, open: &mut Vec<String>, closed: &mut Vec<String>) {
    if let Some(session) = &node.session {
        let into = if session.closed { &mut *closed } else { &mut *open };
        into.push(session.session_id.clone());
    }
    node.children.iter().for_each(|child| identities(child, open, closed));
}
