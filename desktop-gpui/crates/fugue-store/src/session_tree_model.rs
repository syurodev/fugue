//! The sidebar tree's state and every transition on it (FUG-406). It holds no GPUI and makes no call: each
//! transition returns the reads the store must send, so every rule is a plain test.
//!
//! The host groups, folds, pages and filters (`ListSessionTree`); this state keeps what the host does not:
//! the selection by session id, which rows the user folded, the closed fold's open flag and page count (sent
//! with every read), the typed filter and the keyboard cursor.
//!
//! Reads are coalesced and settled. A signal (a topic fired, the filter changed, the age timer) starts a round
//! when nothing is in flight: one tree read per known workspace, preceded by the workspace list only when the
//! signal is a `Signal::Workspaces` (the `workspaces` topic) or no list was read yet. While a read is in flight
//! a signal only marks the state dirty. When the last read answers and the state is dirty the next round waits
//! `SETTLE` (the store runs the timer: `take_settle`, then `settled`), so a stream of activity ticks costs at most
//! one round per `SETTLE`. Every read takes a call number as it
//! starts (the link does it, as for the vault) and an answer is applied only when it is newer than the newest
//! applied for the same target, so a slow answer never overwrites a newer one.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use fugue_hostlink::{RpcFailure, SessionTree, TreeRequest, Workspace};

use crate::session_tree_rows::Row;

/// How many opened session ids the client reports as seen (the host's limit for the list).
const SEEN_CAP: usize = 256;

/// What a signal says may have moved: the trees only, or the workspace list as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Trees,
    Workspaces,
}

/// A read the store must send now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Workspaces,
    Tree(TreeRequest),
}

/// One workspace: its name, its last tree and its fold and paging state.
#[derive(Clone, Debug)]
pub struct WorkspaceTree {
    pub id: String,
    pub name: String,
    /// `None` until the first answer.
    pub tree: Option<SessionTree>,
    /// The call number of the newest answer applied, a failure included.
    seq: u64,
    /// The newest answer was a failure: the tree on screen may be out of date.
    pub stale: bool,
    /// The closed fold is open; sent to the host, which then lists closed sessions.
    pub closed_open: bool,
    /// How many pages of closed sessions the open fold shows (at least 1, ten per page).
    pub pages: u32,
}

impl WorkspaceTree {
    fn new(id: String, name: String) -> Self {
        Self { id, name, tree: None, seq: 0, stale: false, closed_open: false, pages: 1 }
    }
}

/// The least time between the end of one round and the start of the next.
pub const SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Default)]
pub struct TreeState {
    pub(crate) workspaces: Vec<WorkspaceTree>,
    workspaces_seq: u64,
    pub(crate) selected: Option<String>,
    seen: Vec<String>,
    /// Row keys the user folded; absent means open.
    pub(crate) collapsed: HashSet<String>,
    /// The typed filter, trimmed. The host applies it.
    pub(crate) query: String,
    /// The row the keyboard stands on, by key, so a read does not move it.
    pub(crate) cursor: Option<String>,
    /// Reads sent and not yet answered.
    pending: usize,
    /// A signal came while reads were in flight or settling; `dirty_workspaces` if it asked for the list too.
    dirty: bool,
    dirty_workspaces: bool,
    /// The last round ended dirty and waits `SETTLE` before the next one.
    settling: bool,
    /// `settling` was just set and the store has not been told yet.
    settling_requested: bool,
    /// Bumped by every change a row can show; the rows are rebuilt only when it moved.
    rev: u64,
    rows_cache: RefCell<Option<(u64, Rc<Vec<Row>>)>>,
    /// The demo has no host: the filter is applied here and nothing is read.
    pub(crate) offline: bool,
}

impl TreeState {
    /// A state that shows these trees and reads nothing (the demo).
    pub fn offline(workspaces: Vec<(Workspace, SessionTree)>) -> Self {
        let mut state = Self { offline: true, ..Self::default() };
        for (workspace, tree) in workspaces {
            let mut ws = WorkspaceTree::new(workspace.id, workspace.name);
            ws.tree = Some(tree);
            state.workspaces.push(ws);
        }
        state
    }

    /// The host is gone: what was listed is not shown, and nothing in flight will answer.
    pub fn clear(&mut self) {
        self.workspaces.clear();
        self.pending = 0;
        self.dirty = false;
        self.dirty_workspaces = false;
        self.touch();
    }

    /// A change a row can show.
    pub(crate) fn touch(&mut self) {
        self.rev += 1;
    }

    /// The rows, built again only when something they show has changed.
    pub fn rows(&self) -> Rc<Vec<Row>> {
        if let Some((rev, rows)) = &*self.rows_cache.borrow() {
            if *rev == self.rev {
                return rows.clone();
            }
        }
        let rows = Rc::new(self.build_rows());
        *self.rows_cache.borrow_mut() = Some((self.rev, rows.clone()));
        rows
    }

    pub fn workspaces(&self) -> &[WorkspaceTree] {
        &self.workspaces
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn cursor(&self) -> Option<&str> {
        self.cursor.as_deref()
    }

    /// True while a filter is typed: every group is open and cannot be folded.
    pub fn force_open(&self) -> bool {
        !self.query.is_empty()
    }

    fn start(&mut self, read: Read, out: &mut Vec<Read>) {
        self.pending += 1;
        out.push(read);
    }

    /// One read answered (applied or dropped). When it was the last and a signal came meanwhile, the next round
    /// waits `SETTLE`: `take_settle` says so, and `settled` starts it.
    fn finish_one(&mut self) {
        self.pending = self.pending.saturating_sub(1);
        if self.pending == 0 && self.dirty && !self.settling {
            self.settling = true;
            self.settling_requested = true;
        }
    }

    /// True once when a settle wait must start. The store arms its timer and calls `settled` when it fires.
    pub fn take_settle(&mut self) -> bool {
        std::mem::take(&mut self.settling_requested)
    }

    /// The settle wait is over: starts the round the signals asked for.
    pub fn settled(&mut self) -> Vec<Read> {
        self.settling = false;
        let mut out = Vec::new();
        if self.pending == 0 && self.dirty {
            let workspaces = std::mem::take(&mut self.dirty_workspaces);
            self.dirty = false;
            self.start_round(workspaces, &mut out);
        }
        out
    }

    fn start_round(&mut self, workspaces: bool, out: &mut Vec<Read>) {
        if workspaces || self.workspaces_seq == 0 {
            self.start(Read::Workspaces, out);
            return;
        }
        let ids: Vec<String> = self.workspaces.iter().map(|w| w.id.clone()).collect();
        for id in ids {
            self.read_workspace(&id, out);
        }
    }

    /// The tree may have moved. Starts a round when nothing is in flight or waiting, else asks for one.
    pub fn signal(&mut self, kind: Signal) -> Vec<Read> {
        let mut out = Vec::new();
        if self.offline {
            return out;
        }
        let workspaces = kind == Signal::Workspaces;
        if self.pending > 0 || self.settling {
            self.dirty = true;
            self.dirty_workspaces |= workspaces;
        } else {
            self.start_round(workspaces, &mut out);
        }
        out
    }

    /// A new connection: nothing sent before it will answer, so the count starts again. It reads nothing: the
    /// topics send a snapshot on a new subscription, which is a signal, and a resumed one replays what was missed.
    pub fn reconnected(&mut self) {
        self.pending = 0;
        self.dirty = false;
        self.dirty_workspaces = false;
        self.settling = false;
        self.settling_requested = false;
    }

    /// The request for one workspace, from the filter, the selection and the workspace's fold.
    fn request(&self, ws: &WorkspaceTree) -> TreeRequest {
        let filtering = !self.query.is_empty();
        // A filter that names the workspace lists all of its sessions: the host takes an empty query with filtering on.
        let names_it = filtering && ws.name.to_lowercase().contains(&self.query.to_lowercase());
        TreeRequest {
            workspace_id: ws.id.clone(),
            query: if names_it { String::new() } else { self.query.clone() },
            filtering,
            // TODO(FUG-406): the sessions shown in slots must be pinned here as well once slots land.
            pinned: self.selected.iter().cloned().collect(),
            seen: self.seen.clone(),
            closed_expanded: ws.closed_open,
            closed_pages: ws.pages,
        }
    }

    fn read_workspace(&mut self, id: &str, out: &mut Vec<Read>) {
        if self.offline {
            return;
        }
        if let Some(ws) = self.workspaces.iter().find(|w| w.id == id) {
            let request = self.request(ws);
            self.start(Read::Tree(request), out);
        }
    }

    /// The workspaces answered. An answer older than the newest applied is dropped; a failure keeps the list.
    pub fn on_workspaces(&mut self, seq: u64, result: Result<Vec<Workspace>, RpcFailure>) -> Vec<Read> {
        let mut out = Vec::new();
        if let (true, Ok(listed)) = (seq > self.workspaces_seq, result) {
            self.workspaces_seq = seq;
            let mut kept = std::mem::take(&mut self.workspaces);
            let mut next: Vec<WorkspaceTree> = listed
                .into_iter()
                .map(|w| match kept.iter().position(|k| k.id == w.id) {
                    Some(at) => WorkspaceTree { name: w.name, ..kept.swap_remove(at) },
                    None => WorkspaceTree::new(w.id, w.name),
                })
                .collect();
            next.sort_by_cached_key(|w| (w.name.to_lowercase(), w.id.clone()));
            self.workspaces = next;
            self.touch();
            let ids: Vec<String> = self.workspaces.iter().map(|w| w.id.clone()).collect();
            for id in ids {
                self.read_workspace(&id, &mut out);
            }
        }
        self.finish_one();
        out
    }

    /// One workspace's tree answered. Dropped when it is not newer than what is applied for that workspace.
    pub fn on_tree(&mut self, seq: u64, workspace_id: &str, result: Result<SessionTree, RpcFailure>) -> Vec<Read> {
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id).filter(|w| seq > w.seq) {
            ws.seq = seq;
            // A failed read leaves the last tree on screen, marked stale; the next signal reads again.
            match result {
                Ok(tree) => {
                    ws.stale = false;
                    let live = live_keys(workspace_id, &tree);
                    ws.tree = Some(tree);
                    let prefix = format!("{workspace_id}/");
                    // A fold of a node the host no longer lists is forgotten, so the set cannot grow without bound.
                    self.collapsed.retain(|k| !k.starts_with(&prefix) || live.contains(k));
                }
                Err(_) => ws.stale = true,
            }
            self.touch();
        }
        self.finish_one();
        Vec::new()
    }

    /// Where a session is, and its row, if the sidebar holds it.
    pub fn find_session(&self, session_id: &str) -> Option<(&WorkspaceTree, &fugue_hostlink::TreeRow)> {
        self.workspaces.iter().find_map(|ws| {
            let tree = ws.tree.as_ref()?;
            let in_open = tree.open.iter().find_map(|n| find_in_node(n, session_id));
            in_open.or_else(|| tree.closed.iter().find(|r| r.session_id == session_id)).map(|row| (ws, row))
        })
    }

    /// The first session the sidebar lists, for the app to open on.
    pub fn first_session(&self) -> Option<String> {
        self.rows().iter().find_map(|row| row.session_id().map(str::to_owned))
    }

    /// The workspace of a session that is closed, if the sidebar holds it.
    fn closed_workspace_of(&self, id: &str) -> Option<String> {
        self.find_session(id).filter(|(_, row)| row.closed).map(|(ws, _)| ws.id.clone())
    }

    /// Opens a session: it is the selection from now on and is reported as pinned and seen. A closed session
    /// (this one or the one left) is read again, because the host keeps a closed selection in the open part.
    pub fn select(&mut self, id: &str) -> Vec<Read> {
        let mut again: Vec<String> = self.selected.iter().chain([&id.to_owned()]).filter_map(|s| self.closed_workspace_of(s)).collect();
        again.sort();
        again.dedup();
        self.selected = Some(id.to_owned());
        self.touch();
        self.seen.retain(|s| s != id);
        self.seen.push(id.to_owned());
        let excess = self.seen.len().saturating_sub(SEEN_CAP);
        self.seen.drain(..excess);
        let mut out = Vec::new();
        for ws in again {
            self.read_workspace(&ws, &mut out);
        }
        out
    }

    /// The filter text changed. A change is a signal, so typing coalesces into the round already running.
    pub fn set_query(&mut self, text: &str) -> Vec<Read> {
        let text = text.trim();
        if text == self.query {
            return Vec::new();
        }
        self.query = text.to_owned();
        self.touch();
        // A filter changes what each tree holds, not which workspaces exist.
        self.signal(Signal::Trees)
    }

    /// Opens or closes a workspace's closed fold. The fold lives on the host side of the call, so it is read.
    pub fn toggle_closed(&mut self, workspace_id: &str) -> Vec<Read> {
        let mut out = Vec::new();
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id) {
            ws.closed_open = !ws.closed_open;
            ws.pages = 1;
            self.touch();
            self.read_workspace(workspace_id, &mut out);
        }
        out
    }

    /// "Show more": one more page of closed sessions.
    pub fn show_more(&mut self, workspace_id: &str) -> Vec<Read> {
        let mut out = Vec::new();
        if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id) {
            ws.pages = ws.pages.saturating_add(1);
            self.touch();
            self.read_workspace(workspace_id, &mut out);
        }
        out
    }

    /// Folds or unfolds a row (a workspace, a branch or a team lead). Client state only: nothing is read.
    pub fn toggle_fold(&mut self, key: &str) {
        if self.force_open() {
            return;
        }
        if !self.collapsed.remove(key) {
            self.collapsed.insert(key.to_owned());
        }
        self.touch();
    }
}

/// The fold keys of every node of a tree (the same keys `rows` builds), and its workspace's own.
fn live_keys(workspace_id: &str, tree: &SessionTree) -> HashSet<String> {
    fn walk(prefix: &str, node: &fugue_hostlink::TreeNode, out: &mut HashSet<String>) {
        out.insert(format!("{prefix}/{}", node.key));
        node.children.iter().for_each(|c| walk(prefix, c, out));
    }
    let mut out = HashSet::new();
    tree.open.iter().for_each(|n| walk(workspace_id, n, &mut out));
    out
}

fn find_in_node<'a>(node: &'a fugue_hostlink::TreeNode, id: &str) -> Option<&'a fugue_hostlink::TreeRow> {
    node.session.as_ref().filter(|s| s.session_id == id).or_else(|| node.children.iter().find_map(|c| find_in_node(c, id)))
}

#[cfg(test)]
#[path = "session_tree_tests.rs"]
mod tests;
