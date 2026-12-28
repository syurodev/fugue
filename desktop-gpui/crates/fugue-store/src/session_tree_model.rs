//! The sidebar tree's state and every transition on it (FUG-406). It holds no GPUI and makes no call: each
//! transition returns the reads the store must send, so every rule is a plain test.
//!
//! The host orders, pages and filters (`ListSessionTree`); this state keeps what the host does not:
//! the selection by session id, which rows the user folded, how far down each list reaches (sent with every
//! read), the typed filter and the keyboard cursor.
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
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use fugue_hostlink::{RpcFailure, SessionTree, TreeRequest, Workspace};

use crate::session_tree_rows::Row;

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

/// One workspace: its name and its last tree.
#[derive(Clone, Debug)]
pub struct WorkspaceTree {
    pub id: String,
    pub name: String,
    /// `None` until the first answer.
    pub tree: Option<SessionTree>,
    /// The call number of the newest answer applied, a failure included.
    pub(crate) seq: u64,
    /// The newest answer was a failure: the tree on screen may be out of date.
    pub stale: bool,
}

impl WorkspaceTree {
    fn new(id: String, name: String) -> Self {
        Self { id, name, tree: None, seq: 0, stale: false }
    }
}

/// The least time between the end of one round and the start of the next.
pub const SETTLE: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(Default)]
pub struct TreeState {
    pub(crate) workspaces: Vec<WorkspaceTree>,
    workspaces_seq: u64,
    /// The host has listed the workspaces on this connection; without it an empty tree is still being waited for.
    pub(crate) listed: bool,
    /// The first read of the list failed, so nothing is being waited for.
    pub(crate) list_failed: bool,
    pub(crate) selected: Option<String>,
    /// The sessions shown in slots (`session_tree_shown.rs`).
    pub(crate) shown: crate::session_tree_shown::Shown,
    /// How far down each workspace's list reaches. It outlives a lost host.
    pub(crate) reach: HashMap<String, crate::session_tree_reach::Reach>,
    /// Row keys the user folded; absent means open.
    pub(crate) collapsed: HashSet<String>,
    pub(crate) presses: crate::presses::Presses,
    /// The typed filter, trimmed. The host applies it.
    pub(crate) query: String,
    /// The row the keyboard stands on, by key, so a read does not move it.
    pub(crate) cursor: Option<String>,
    /// Enter was pressed on "Show more" and the cursor waits for the rows it brings (`session_tree_reach.rs`).
    pub(crate) follow: Option<crate::session_tree_reach::Follow>,
    /// Moves when the cursor is put somewhere the view has to scroll to.
    pub(crate) moved: u64,
    /// Reads sent and not yet answered.
    pub(crate) pending: usize,
    /// A signal came while reads were in flight or settling; `dirty_workspaces` if it asked for the list too.
    pub(crate) dirty: bool,
    pub(crate) dirty_workspaces: bool,
    /// The last round ended dirty and waits `SETTLE` before the next one.
    pub(crate) settling: bool,
    /// `settling` was just set and the store has not been told yet.
    settling_requested: bool,
    /// Bumped by every change a row can show; the rows are rebuilt only when it moved.
    pub(crate) rev: u64,
    rows_cache: RefCell<Option<(u64, Rc<Vec<Row>>)>>,
    /// The demo has no host: the filter is applied here and nothing is read.
    pub(crate) offline: bool,
}

/// The key a workspace's row (and its fold) is known by.
pub(crate) fn workspace_key(workspace_id: &str) -> String {
    format!("w:{workspace_id}")
}

impl TreeState {
    /// A state that shows these trees and reads nothing (the demo).
    pub fn offline(workspaces: Vec<(Workspace, SessionTree)>) -> Self {
        let mut state = Self { offline: true, listed: true, ..Self::default() };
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
        self.listed = false;
        self.list_failed = false;
        self.pending = 0;
        self.dirty = false;
        self.dirty_workspaces = false;
        self.follow = None;
        self.touch();
    }

    /// Moves with every change a row can show; equal values mean the same tree, so a view that derived something from
    /// it (Quick Open's entries) can keep what it built.
    pub fn rev(&self) -> u64 {
        self.rev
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
        // The rows "Show more" asked for before the drop may never come.
        self.follow = None;
    }

    /// The request for one workspace, from the filter, the selection and how far its list reaches.
    fn request(&self, ws: &WorkspaceTree) -> TreeRequest {
        let filtering = !self.query.is_empty();
        // A filter that names the workspace lists all of its sessions: the host takes an empty query with filtering on.
        let names_it = filtering && ws.name.to_lowercase().contains(&self.query.to_lowercase());
        let reach = self.reach_of(&ws.id);
        TreeRequest {
            workspace_id: ws.id.clone(),
            query: if names_it { String::new() } else { self.query.clone() },
            filtering,
            pinned: self.pinned(),
            shown_rows: reach.rows,
            shown_floor: reach.floor,
        }
    }

    pub(crate) fn read_workspace(&mut self, id: &str, out: &mut Vec<Read>) {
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
        if result.is_err() && seq > self.workspaces_seq && !self.listed {
            self.list_failed = true;
            self.touch();
        }
        if let (true, Ok(listed)) = (seq > self.workspaces_seq, result) {
            self.workspaces_seq = seq;
            self.listed = true;
            self.list_failed = false;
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

    /// One workspace's tree answered. Dropped when it is not newer than what is applied for that workspace; read
    /// again when it was asked before the list grew (`session_tree_reach.rs`).
    pub fn on_tree(&mut self, seq: u64, workspace_id: &str, result: Result<SessionTree, RpcFailure>) -> Vec<Read> {
        let mut out = Vec::new();
        if self.workspaces.iter().any(|w| w.id == workspace_id && seq > w.seq) {
            let short = matches!(&result, Ok(tree) if !self.reached(workspace_id, &tree.shown_floor));
            if let Some(ws) = self.workspaces.iter_mut().find(|w| w.id == workspace_id) {
                ws.seq = seq;
                // A failed read leaves the last tree on screen, marked stale; the next signal reads again.
                match result {
                    Ok(_) if short => {}
                    Ok(tree) => {
                        ws.stale = false;
                        let live = live_keys(workspace_id, &tree);
                        ws.tree = Some(tree);
                        let prefix = format!("{workspace_id}/");
                        // A fold of a node the host no longer lists is forgotten, so the set cannot grow without bound.
                        self.collapsed.retain(|k| !k.starts_with(&prefix) || live.contains(k));
                    }
                    Err(_) => {
                        ws.stale = true;
                        // The rows "Show more" asked for did not come: a much later read must not move the cursor.
                        self.follow.take_if(|follow| follow.workspace_id == workspace_id);
                    }
                }
            }
            if short {
                self.read_workspace(workspace_id, &mut out);
            }
            self.touch();
            self.follow_more();
        }
        self.finish_one();
        out
    }

    /// The session the app opens on: the first listed one that is not closed. A closed one is taken only when no
    /// workspace is waited for any more, since a later answer may list one that is not.
    pub fn first_session(&self) -> Option<String> {
        let rows = self.rows();
        let open = rows.iter().find(|row| !row.kind.closed() && row.session_id().is_some());
        let answered = self.workspaces.iter().all(|ws| ws.tree.is_some() || ws.stale);
        let any = || rows.iter().find(|row| row.session_id().is_some()).filter(|_| answered);
        open.or_else(any).and_then(|row| row.session_id().map(str::to_owned))
    }

    /// The filter text changed. A change is a signal, so typing coalesces into the round already running.
    pub fn set_query(&mut self, text: &str) -> Vec<Read> {
        let text = text.trim();
        if text == self.query {
            return Vec::new();
        }
        self.query = text.to_owned();
        self.follow = None;
        self.touch();
        // A filter changes what each tree holds, not which workspaces exist.
        self.signal(Signal::Trees)
    }

    /// Folds or unfolds a row (a workspace or a team lead). Client state only: nothing is read.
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

#[cfg(test)]
#[path = "session_tree_tests.rs"]
pub(crate) mod tests;
