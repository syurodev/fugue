//! The sidebar tree as a flat list of rows, and the keyboard on it (FUG-406). The host's tree is walked once per
//! frame with the folds applied; the view draws the rows in order and the keyboard moves over the same list, so
//! what is drawn and what the arrow keys reach cannot disagree. Row keys are stable across reads, which is what
//! keeps the cursor and the folds where they were.

use fugue_hostlink::{NodeKind, RowState, TreeNode, TreeRow};

use crate::session_tree_model::{workspace_key, Read, TreeState, WorkspaceTree};

/// The note under a workspace whose sessions the host has not answered yet.
pub const LOADING_NOTE: &str = "Loading…";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// `stale`: the last read of this workspace failed, so what is shown may be out of date.
    Workspace {
        id: String,
        name: String,
        stale: bool,
        /// Why New session is off here, in the host's words; empty when it is not.
        blocked: String,
    },
    Lead {
        session: TreeRow,
        member_count: u32,
        combined: RowState,
    },
    Member(TreeRow),
    Session(TreeRow),
    ShowMore {
        workspace_id: String,
        remaining: u32,
    },
    /// A line of plain text under a workspace or in place of the list: "Loading…", "No sessions match".
    Note(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Stable across reads: the workspace id and the host's node key, or a prefix and the ids that name the row.
    pub key: String,
    /// 0 for a workspace.
    pub depth: usize,
    pub kind: RowKind,
    /// `Some` for a row that folds: whether its children are shown.
    pub expanded: Option<bool>,
}

impl RowKind {
    /// A session that runs or asks for something now: not closed, and not merely failed.
    pub fn at_work(&self) -> bool {
        match self {
            Self::Lead { session, combined, .. } => combined.at_work() || session.state.at_work(),
            Self::Member(row) | Self::Session(row) => row.state.at_work() && !row.closed,
            _ => false,
        }
    }

    /// A row of a session with nothing going on; a lead's is its team's state.
    pub fn idle(&self) -> bool {
        match self {
            Self::Lead { session, combined, .. } => combined.idle() && session.state.idle(),
            Self::Member(row) | Self::Session(row) => row.state.idle(),
            _ => false,
        }
    }
}

impl Row {
    /// What makes this row the same item from one read to the next, for the rows that can arrive: a workspace or a
    /// session, by their ids.
    pub fn identity(&self) -> Option<&str> {
        match &self.kind {
            RowKind::Workspace { id, .. } => Some(id),
            RowKind::Lead { session: row, .. } | RowKind::Member(row) | RowKind::Session(row) => Some(&row.session_id),
            _ => None,
        }
    }

    /// The session this row opens, if it is one.
    pub fn session_id(&self) -> Option<&str> {
        match &self.kind {
            RowKind::Lead { session: row, .. } | RowKind::Member(row) | RowKind::Session(row) => Some(&row.session_id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
}

impl TreeState {
    /// The visible rows: every workspace, its tree with folded rows' children left out, with "Show more" between the newest and the older ones listed. While a filter is typed every row is open and a workspace with no match is left out.
    pub(crate) fn build_rows(&self) -> Vec<Row> {
        let force = self.force_open();
        let mut rows = Vec::new();
        for ws in &self.workspaces {
            let Some(tree) = &ws.tree else {
                let open = !self.collapsed.contains(&workspace_key(&ws.id));
                rows.push(self.workspace_row(ws, open));
                if open {
                    let note = if ws.stale { "Could not load the sessions" } else { LOADING_NOTE };
                    rows.push(Row { key: format!("n:{}", ws.id), depth: 1, kind: RowKind::Note(note), expanded: None });
                }
                continue;
            };
            let mut body = Vec::new();
            let listed = self.listing(&ws.id, tree);
            for node in listed.above {
                self.push_node(&mut body, ws, node, 1);
            }
            if listed.hidden > 0 && !force {
                body.push(Row {
                    key: format!("m:{}", ws.id),
                    depth: 1,
                    kind: RowKind::ShowMore { workspace_id: ws.id.clone(), remaining: listed.hidden },
                    expanded: None,
                });
            }
            for node in listed.below {
                self.push_node(&mut body, ws, node, 1);
            }
            if force && body.is_empty() {
                continue;
            }
            let open = force || !self.collapsed.contains(&workspace_key(&ws.id));
            rows.push(self.workspace_row(ws, open));
            if open {
                rows.extend(body);
            }
        }
        if force && rows.is_empty() && !self.workspaces.is_empty() && self.workspaces.iter().all(|w| w.tree.is_some()) {
            rows.push(Row { key: "n:empty".into(), depth: 0, kind: RowKind::Note("No sessions match"), expanded: None });
        }
        rows
    }

    fn workspace_row(&self, ws: &WorkspaceTree, open: bool) -> Row {
        Row {
            key: workspace_key(&ws.id),
            depth: 0,
            kind: RowKind::Workspace {
                id: ws.id.clone(),
                name: ws.name.clone(),
                stale: ws.stale,
                blocked: ws.tree.as_ref().map(|tree| tree.new_session_blocked.clone()).unwrap_or_default(),
            },
            expanded: Some(open),
        }
    }

    /// The offline demo filters here; with a host the host has already filtered.
    fn shows(&self, row: &TreeRow) -> bool {
        if !self.offline || self.query.is_empty() {
            return true;
        }
        let q = self.query.to_lowercase();
        [&row.title, &row.status_line, &row.branch].iter().any(|field| field.to_lowercase().contains(&q))
    }

    fn push_node(&self, out: &mut Vec<Row>, ws: &WorkspaceTree, node: &TreeNode, depth: usize) {
        let key = format!("{}/{}", ws.id, node.key);
        let foldable = !node.children.is_empty();
        let open = self.force_open() || !self.collapsed.contains(&key);
        let kind = match (node.kind, &node.session) {
            (NodeKind::Lead, Some(s)) if self.shows(s) => {
                RowKind::Lead { session: s.clone(), member_count: node.member_count, combined: node.combined.unwrap_or(RowState::Closed) }
            }
            (NodeKind::Member, Some(s)) if self.shows(s) => RowKind::Member(s.clone()),
            (NodeKind::Session, Some(s)) if self.shows(s) => RowKind::Session(s.clone()),
            // A row that should carry a session and has none, or one the offline filter hides, is not drawn.
            _ => return,
        };
        out.push(Row { key, depth, kind, expanded: foldable.then_some(open) });
        if open {
            for child in &node.children {
                self.push_node(out, ws, child, depth + 1);
            }
        }
    }

    fn cursor_index(&self, rows: &[Row]) -> Option<usize> {
        let by_cursor = self.cursor.as_deref().and_then(|k| rows.iter().position(|r| r.key == k));
        by_cursor.or_else(|| self.selected.as_deref().and_then(|s| rows.iter().position(|r| r.session_id() == Some(s))))
    }

    /// Puts the cursor on a row, by key.
    pub fn set_cursor(&mut self, key: &str) {
        self.follow = None;
        self.cursor = Some(key.to_owned());
        self.touch();
    }

    /// Up and down move the cursor; left folds an open row, or goes to its parent; right unfolds a closed row,
    /// or goes to its first child. All of it is client state.
    pub fn navigate(&mut self, nav: Nav) -> Vec<Read> {
        // A cursor the user moved does not follow "Show more" any more, also when it comes back to it.
        self.follow = None;
        let rows = self.rows();
        if rows.is_empty() {
            return Vec::new();
        }
        let last = rows.len() - 1;
        let at = self.cursor_index(&rows);
        let go = |state: &mut Self, i: usize| {
            state.cursor = Some(rows[i].key.clone());
            state.touch();
        };
        match (nav, at) {
            (Nav::Home, _) => go(self, 0),
            (Nav::End, _) => go(self, last),
            (Nav::Down, None) => go(self, 0),
            (Nav::Up, None) => go(self, last),
            (Nav::Down, Some(i)) => go(self, (i + 1).min(last)),
            (Nav::Up, Some(i)) => go(self, i.saturating_sub(1)),
            (Nav::Left | Nav::Right, None) => go(self, 0),
            (Nav::Left, Some(i)) => {
                if rows[i].expanded == Some(true) && !self.force_open() {
                    self.toggle_row(&rows[i]);
                    return Vec::new();
                }
                if let Some(parent) = rows[..i].iter().rposition(|r| r.depth + 1 == rows[i].depth) {
                    go(self, parent);
                }
            }
            (Nav::Right, Some(i)) => match rows[i].expanded {
                Some(false) => self.toggle_row(&rows[i]),
                Some(true) if rows.get(i + 1).is_some_and(|next| next.depth > rows[i].depth) => go(self, i + 1),
                _ => {}
            },
        }
        Vec::new()
    }

    /// Enter on the cursor row, or a click on a row. A session row opens (the id comes back for the caller to
    /// show); a workspace folds; "Show more" adds a page.
    pub fn activate(&mut self, key: &str) -> (Option<String>, Vec<Read>) {
        self.follow = None;
        self.press(key)
    }

    fn press(&mut self, key: &str) -> (Option<String>, Vec<Read>) {
        self.cursor = Some(key.to_owned());
        self.touch();
        let Some(row) = self.rows().iter().find(|r| r.key == key).cloned() else { return (None, Vec::new()) };
        if let Some(id) = row.session_id() {
            return (Some(id.to_owned()), Vec::new());
        }
        match &row.kind {
            RowKind::ShowMore { workspace_id, .. } => (None, self.show_more(workspace_id)),
            _ => {
                self.toggle_row(&row);
                (None, Vec::new())
            }
        }
    }

    /// Enter on the row the keyboard stands on.
    pub fn activate_cursor(&mut self) -> (Option<String>, Vec<Read>) {
        let rows = self.rows();
        match self.cursor_index(&rows) {
            Some(i) => {
                self.follow = None;
                if let RowKind::ShowMore { workspace_id, .. } = &rows[i].kind {
                    self.cursor = Some(rows[i].key.clone());
                    self.follow_from(workspace_id);
                }
                self.press(&rows[i].key.clone())
            }
            None => (None, Vec::new()),
        }
    }

    /// When the user last folded or unfolded the row of `key`.
    pub fn pressed(&self, key: &str) -> Option<crate::Press> {
        self.presses.get(key)
    }

    /// The chevron of the row with this key.
    pub fn toggle_key(&mut self, key: &str) {
        self.follow = None;
        self.cursor = Some(key.to_owned());
        self.touch();
        if let Some(row) = self.rows().iter().find(|r| r.key == key).cloned() {
            self.toggle_row(&row);
        }
    }

    /// The chevron of a row: fold or unfold it. A fold is client state: nothing is read.
    pub fn toggle_row(&mut self, row: &Row) {
        self.presses.press(&row.key, std::time::Instant::now());
        if matches!(row.kind, RowKind::Workspace { .. } | RowKind::Lead { .. }) {
            self.toggle_fold(&row.key);
        }
    }
}
