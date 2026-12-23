//! Which items of a list that is on screen arrived just now, and so fade in (FUG-574), with no GPUI. An item is known
//! by its identity: one that was there when the list first showed, or that comes back into view by a fold, a filter or
//! a scroll, is not new. One fade is the transcript's (`row_motion.rs`); the items of a burst fade together.

use std::collections::HashSet;

use crate::row_motion::{Fade, RowEnter};
use crate::session_tree_model::TreeState;
use crate::session_tree_rows::RowKind;
use crate::transcript::now_ms;
use fugue_hostlink::{NodeKind, TreeNode};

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
/// nothing new. A workspace's first answer, the closed sessions and anything listed while a filter is typed are
/// history.
#[derive(Default)]
pub struct TreeArrivals {
    arrivals: Arrivals,
    rev: Option<u64>,
    /// Workspaces whose sessions have been listed once.
    loaded: HashSet<String>,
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
        let (mut fresh, mut quiet) = (Vec::new(), Vec::new());
        let mut loaded = HashSet::new();
        for ws in tree.workspaces() {
            fresh.push(ws.id.clone());
            let Some(listing) = &ws.tree else { continue };
            loaded.insert(ws.id.clone());
            let into = if self.loaded.contains(&ws.id) { &mut fresh } else { &mut quiet };
            listing.open.iter().for_each(|node| identities(&ws.id, node, into));
            quiet.extend(listing.closed.iter().map(|row| row.session_id.clone()));
        }
        if hush {
            quiet.append(&mut fresh);
        }
        self.loaded = loaded;
        let fresh: Vec<&str> = fresh.iter().map(String::as_str).collect();
        let quiet: Vec<&str> = quiet.iter().map(String::as_str).collect();
        self.arrivals.observe_at(&fresh, &quiet, now);
    }

    #[cfg(test)]
    pub(crate) fn fade_at(&self, identity: &str, kind: &RowKind, now: u64) -> bool {
        !matches!(kind, RowKind::Closed(_)) && self.arrivals.enter_fade(identity, now).is_some()
    }

    /// The fade of the row of this kind and identity, if it arrived a moment ago.
    pub fn fade(&self, identity: &str, kind: &RowKind, reduced_motion: bool) -> Option<Fade> {
        match kind {
            RowKind::Closed(_) => None,
            _ => self.arrivals.fade(identity, reduced_motion),
        }
    }
}

/// The identity of every row a node can draw, the same ones `Row::identity` gives.
fn identities(workspace_id: &str, node: &TreeNode, out: &mut Vec<String>) {
    match (node.kind, &node.session) {
        (NodeKind::Branch, _) => out.push(format!("{workspace_id}/{}", node.key)),
        (_, Some(session)) => out.push(session.session_id.clone()),
        _ => {}
    }
    node.children.iter().for_each(|child| identities(workspace_id, child, out));
}
