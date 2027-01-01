//! Which items of a list that is on screen arrived just now, and so fade in (FUG-574), with no GPUI. An item is known
//! by its identity: one that was there when the list first showed, or that comes back into view by a fold, a filter or
//! a scroll, is not new. One fade is the transcript's (`row_motion.rs`); the items of a burst fade together.

use std::collections::{HashMap, HashSet};

use crate::row_motion::{Fade, RowEnter};
use crate::session_tree_model::TreeState;
use crate::transcript::now_ms;
use fugue_hostlink::{SidebarView, TreeNode};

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

    /// What arrived was shown whole, without motion: it does not fade when motion comes back.
    pub fn hush(&mut self) {
        self.enter.settle_all();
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
    /// Workspaces whose sessions have been listed once, with how many each hid and the ids it listed.
    loaded: HashMap<String, (u32, HashSet<String>, SidebarView)>,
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
            // How many of the rows, from the top, can be new. A list that hides fewer than before had older ones come
            // out: then only what stands above all that was listed is.
            let new = match self.loaded.get(&ws.id) {
                None => 0,
                // Another view brings rows that were there all along.
                Some((.., view)) if *view != ws.shown.0 => 0,
                Some((hidden, ..)) if *hidden <= listing.remaining => listing.open.len(),
                Some((_, listed, _)) => listing.open.iter().position(|node| any_of(node, listed)).unwrap_or(0),
            };
            let mut listed = HashSet::new();
            for (at, node) in listing.open.iter().enumerate() {
                let (mut open, mut done) = (Vec::new(), Vec::new());
                identities(node, &mut open, &mut done);
                listed.extend(open.iter().chain(&done).cloned());
                // A closed session is history.
                closed.append(&mut done);
                if at < new { &mut fresh } else { &mut quiet }.append(&mut open);
            }
            loaded.insert(ws.id.clone(), (listing.remaining, listed, ws.shown.0));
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

    /// See `Arrivals::hush`.
    pub fn hush(&mut self) {
        self.arrivals.hush();
    }

    /// The fade of the row of this identity, if it arrived a moment ago.
    pub fn fade(&self, identity: &str, reduced_motion: bool) -> Option<Fade> {
        self.arrivals.fade(identity, reduced_motion)
    }
}

fn any_of(node: &TreeNode, ids: &HashSet<String>) -> bool {
    node.session.as_ref().is_some_and(|s| ids.contains(&s.session_id)) || node.children.iter().any(|child| any_of(child, ids))
}

/// The identity of every row a node can draw, the same ones `Row::identity` gives: the closed ones apart.
fn identities(node: &TreeNode, open: &mut Vec<String>, closed: &mut Vec<String>) {
    if let Some(session) = &node.session {
        let into = if session.closed { &mut *closed } else { &mut *open };
        into.push(session.session_id.clone());
    }
    node.children.iter().for_each(|child| identities(child, open, closed));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_shown_whole_does_not_fade_afterwards() {
        let mut arrivals = Arrivals::default();
        arrivals.observe(&[], &[]);
        arrivals.observe(&["one"], &[]);
        assert!(arrivals.fade("one", false).is_some());
        arrivals.hush();
        assert!(arrivals.fade("one", false).is_none());
    }
}
