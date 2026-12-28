//! The sidebar's view (FUG-693): the order and the activity filter every workspace's list is asked for, what happens
//! to the trees when it changes, and the hold that keeps a list by last activity still under the pointer and the
//! keyboard. The host orders and filters; nothing here does, except in the demo. Pure: no GPUI.

use std::collections::HashMap;

use chrono::TimeZone;
use fugue_hostlink::{Recency, RpcFailure, SessionOrder, SessionTree, SidebarView, TreeNode};

use crate::clock::Clock;
use crate::session_tree_model::{Read, TreeState};

/// When the person's day started, for "Today": the host is told the moment, not the zone.
pub(crate) fn day_start_ms(clock: Clock) -> i64 {
    let start = match clock.utc_offset_secs.and_then(chrono::FixedOffset::east_opt) {
        Some(zone) => midnight(zone, clock.now_ms),
        None => midnight(chrono::Local, clock.now_ms),
    };
    start.unwrap_or_default()
}

/// How long until the person's next midnight, at least a second.
pub(crate) fn until_midnight_ms(clock: Clock) -> u64 {
    let next = match clock.utc_offset_secs.and_then(chrono::FixedOffset::east_opt) {
        Some(zone) => next_midnight(zone, clock.now_ms),
        None => next_midnight(chrono::Local, clock.now_ms),
    };
    let left = next.map_or(86_400_000, |next| next.saturating_sub(clock.now_ms));
    u64::try_from(left).unwrap_or_default().max(1000)
}

fn midnight<Z: TimeZone>(zone: Z, now_ms: i64) -> Option<i64> {
    let day = zone.timestamp_millis_opt(now_ms).single()?.date_naive();
    start_of(zone, day)
}

fn next_midnight<Z: TimeZone>(zone: Z, now_ms: i64) -> Option<i64> {
    let day = zone.timestamp_millis_opt(now_ms).single()?.date_naive().succ_opt()?;
    start_of(zone, day)
}

fn start_of<Z: TimeZone>(zone: Z, day: chrono::NaiveDate) -> Option<i64> {
    // A day with no midnight, a clock set forward then, starts at its first hour there is.
    let first = (0..24).find_map(|hour| zone.from_local_datetime(&day.and_hms_opt(hour, 0, 0)?).earliest());
    first.map(|start| start.timestamp_millis())
}

/// `new` with its rows in the order `old` drew them: the ones `old` had stay where they were, on their side of "Show
/// more", the ones gone are gone, and the ones that are new stand after those above it, so that no row above moves.
pub(crate) fn keep_order(old: &SessionTree, new: SessionTree) -> SessionTree {
    let mut fresh: HashMap<&str, &TreeNode> = new.open.iter().map(|node| (node.key.as_str(), node)).collect();
    let split = (old.rows_above as usize).min(old.open.len());
    let mut kept = |nodes: &[TreeNode]| nodes.iter().filter_map(|node| fresh.remove(node.key.as_str()).cloned()).collect::<Vec<_>>();
    let mut open = kept(&old.open[..split]);
    let mut below = kept(&old.open[split..]);
    let came = new.open.iter().filter(|node| fresh.contains_key(node.key.as_str())).cloned();
    // A filtered list has nothing above "Show more": what is new ends it.
    if old.rows_above == 0 && new.rows_above == 0 {
        below.extend(came);
    } else {
        open.extend(came);
    }
    let rows_above = u32::try_from(open.len()).unwrap_or(u32::MAX);
    open.append(&mut below);
    let rows_above = if new.rows_above == 0 { 0 } else { rows_above };
    SessionTree { open, rows_above, ..new }
}

impl TreeState {
    pub fn view(&self) -> SidebarView {
        self.view
    }

    /// Takes the view chosen. With another one every list starts again at its first page.
    pub fn set_view(&mut self, view: SidebarView) -> Vec<Read> {
        if view == self.view {
            return Vec::new();
        }
        self.view = view;
        self.restart_view()
    }

    /// Forgets how far the lists reached, which belongs to one order and filter, and reads them all.
    pub(crate) fn restart_view(&mut self) -> Vec<Read> {
        self.asked += 1;
        self.reach.clear();
        self.follow = None;
        self.touch();
        if self.offline {
            self.demo_view();
            return Vec::new();
        }
        let mut out = Vec::new();
        let ids: Vec<String> = self.workspaces.iter().map(|ws| ws.id.clone()).collect();
        for id in ids {
            self.read_workspace(&id, &mut out);
        }
        out
    }

    /// The titles were hidden and are not any more: by name the order is another one, and the reach with it.
    pub(crate) fn titles_back(&mut self) -> Option<Vec<Read>> {
        (self.view.order == SessionOrder::Name).then(|| self.restart_view())
    }

    /// The pointer is over a tree, or the keyboard is in it (`holder` says which tree and which of the two), or no
    /// longer. While any holds, a list by last activity keeps its rows where they are.
    pub fn hold(&mut self, holder: (u64, bool), on: bool) {
        let changed = if on { self.holders.insert(holder) } else { self.holders.remove(&holder) };
        if !changed || !self.holders.is_empty() {
            return;
        }
        let mut moved = false;
        for ws in &mut self.workspaces {
            if let Some(latest) = ws.latest.take() {
                ws.tree = Some(latest);
                moved = true;
            }
        }
        if moved {
            self.touch();
        }
    }

    /// Which trees hold the order now.
    #[cfg(any(test, feature = "test-support"))]
    pub fn holders(&self) -> usize {
        self.holders.len()
    }

    /// Puts an answered tree on screen: as the host ordered it, or in the order shown while that is held.
    pub(crate) fn show_tree(&mut self, workspace_id: &str, tree: SessionTree) {
        let held = !self.holders.is_empty() && self.view.order == SessionOrder::Activity;
        let shown = (self.view, self.query.clone());
        let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id) else { return };
        ws.stale = false;
        match &ws.tree {
            // Only the same list is held: another view or filter is another one.
            Some(old) if held && ws.shown == shown => {
                ws.latest = Some(tree.clone());
                ws.tree = Some(keep_order(old, tree));
            }
            _ => {
                ws.latest = None;
                ws.tree = Some(tree);
            }
        }
        ws.shown = shown;
    }

    /// An answer to a read asked under `asked`: one for another view or filter than the one in force is never
    /// applied.
    pub fn answered(&mut self, asked: u64, seq: u64, workspace_id: &str, result: Result<SessionTree, RpcFailure>) -> Vec<Read> {
        if asked != self.asked {
            self.finish_one();
            return Vec::new();
        }
        self.on_tree(seq, workspace_id, result)
    }

    /// One workspace's tree answered. Dropped when it is not newer than what is applied for that workspace; read
    /// again when it was asked before the list grew (`session_tree_reach.rs`).
    pub fn on_tree(&mut self, seq: u64, workspace_id: &str, result: Result<SessionTree, RpcFailure>) -> Vec<Read> {
        let mut out = Vec::new();
        if self.workspaces.iter().any(|w| w.id == workspace_id && seq > w.seq) {
            let short = matches!(&result, Ok(tree) if !self.reached(workspace_id, tree));
            if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id) {
                ws.seq = seq;
                // A failed read leaves the last tree on screen, marked stale; the next signal reads again.
                if result.is_err() {
                    ws.stale = true;
                    // The rows "Show more" asked for did not come: a much later read must not move the cursor.
                    self.follow.take_if(|follow| follow.workspace_id == workspace_id);
                }
            }
            match result {
                Ok(tree) if !short => {
                    let prefix = format!("{workspace_id}/");
                    let live = crate::session_tree_model::live_keys(workspace_id, &tree);
                    // A fold of a node the host no longer lists is forgotten, so the set cannot grow without bound.
                    self.collapsed.retain(|k| !k.starts_with(&prefix) || live.contains(k));
                    self.show_tree(workspace_id, tree);
                }
                Ok(_) => self.read_workspace(workspace_id, &mut out),
                Err(_) => {}
            }
            self.touch();
            self.follow_more();
        }
        self.finish_one();
        out
    }

    /// The demo has no host: it orders and filters what it holds by what its rows say.
    fn demo_view(&mut self) {
        if self.demo_trees.is_empty() {
            self.demo_trees = self.workspaces.iter().filter_map(|ws| ws.tree.clone().map(|tree| (ws.id.clone(), tree))).collect();
        }
        let view = self.view;
        for ws in &mut self.workspaces {
            let Some(mut tree) = self.demo_trees.get(&ws.id).cloned() else { continue };
            let limit = match view.recency {
                Recency::All => u64::MAX,
                Recency::Today => 12 * 60,
                Recency::Week => 7 * 24 * 60,
                Recency::Month => 30 * 24 * 60,
            };
            tree.open.retain(|node| minutes(node) <= limit);
            match view.order {
                SessionOrder::Created => {}
                SessionOrder::Activity => tree.open.sort_by_key(minutes),
                SessionOrder::Name => tree.open.sort_by_cached_key(|node| title(node).to_lowercase()),
            }
            let above = (tree.rows_above as usize).min(tree.open.len());
            tree.rows_above = u32::try_from(above).unwrap_or(u32::MAX);
            tree.remaining = tree.remaining.min(u32::try_from(tree.open.len() - above).unwrap_or(u32::MAX));
            ws.shown.0 = view;
            ws.tree = Some(tree);
        }
    }
}

fn title(node: &TreeNode) -> &str {
    node.session.as_ref().map(|row| row.title.as_str()).unwrap_or_default()
}

/// How long ago a demo row was active, by the age its line ends in; one that is at work is now.
fn minutes(node: &TreeNode) -> u64 {
    let line = node.session.as_ref().map(|row| row.status_line.as_str()).unwrap_or_default();
    let word = line.rsplit(' ').next().unwrap_or_default();
    let unit = match word.chars().last() {
        Some('m') => 1,
        Some('h') => 60,
        Some('d') => 24 * 60,
        _ => return 0,
    };
    word[..word.len() - 1].parse::<u64>().map_or(0, |count| count.saturating_mul(unit))
}

#[cfg(test)]
#[path = "session_tree_view_state_tests.rs"]
mod tests;
