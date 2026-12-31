//! The sidebar's session tree (FUG-406): the plain values the UI receives from `VendorService.ListSessionTree`,
//! their mapping from protobuf, the request a client builds, and the update enum the link sends.
//!
//! The host orders, pages and filters; the client only draws what it answers. Every field that carries
//! meaning (a title, a status line, a state) is the host's, and nothing here derives one. There are no branch rows
//! (FUG-685): a host that still groups by branch has its sessions lifted out of them, in the order it gave.

use super::accounts::RpcFailure;
use super::model::Workspace;
use super::pb::vendors::{
    ListSessionTreeRequest, ListSessionTreeResponse, SessionRow, SessionRowState, SessionSort, SessionTreeNode, SessionTreeNodeKind, Vendor,
};
use super::pulls::{PullState, SessionPulls};
use super::sidebar_view::{Recency, SessionOrder, SidebarView};

/// The host refuses a list longer than this, or a query longer than `MAX_QUERY_BYTES`.
pub const MAX_IDS: usize = 256;
pub const MAX_QUERY_BYTES: usize = 256;

/// The state of a row, as the host computed it. `Unknown` is a value this client does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Ready,
    Running,
    NeedsApproval,
    Waiting,
    Failed,
    Closed,
    Unknown,
}

impl RowState {
    /// A session that runs or asks for something now.
    pub fn at_work(self) -> bool {
        matches!(self, Self::Running | Self::NeedsApproval | Self::Waiting)
    }

    /// Nothing is going on: a ready, detached or closed session, which the user resumes the same way. Its row
    /// shows no dot and no word for the state (FUG-692).
    pub fn idle(self) -> bool {
        matches!(self, Self::Ready | Self::Closed)
    }
}

impl From<SessionRowState> for RowState {
    fn from(state: SessionRowState) -> Self {
        match state {
            SessionRowState::Ready => Self::Ready,
            SessionRowState::Running => Self::Running,
            SessionRowState::NeedsApproval => Self::NeedsApproval,
            SessionRowState::Waiting => Self::Waiting,
            SessionRowState::Failed => Self::Failed,
            SessionRowState::Closed => Self::Closed,
            SessionRowState::Unspecified => Self::Unknown,
        }
    }
}

/// The vendor behind a session, for its one-letter mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VendorKind {
    Claude,
    Codex,
    Agy,
    Other,
}

impl From<Vendor> for VendorKind {
    fn from(vendor: Vendor) -> Self {
        match vendor {
            Vendor::Claude => Self::Claude,
            Vendor::Codex => Self::Codex,
            Vendor::Agy => Self::Agy,
            Vendor::Unspecified => Self::Other,
        }
    }
}

/// One session as the sidebar draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub session_id: String,
    pub title: String,
    pub vendor: VendorKind,
    pub model: String,
    pub state: RowState,
    pub status_detail: String,
    pub pending_count: u32,
    pub closed: bool,
    pub closed_by_error: bool,
    /// The second line: "2h" for an idle session, "needs you · 2 requests". The host reads its own clock for the age.
    pub status_line: String,
    pub role_name: String,
    /// The branch the session started on; empty when none is known.
    pub branch: String,
    /// The last folder of its linked worktree; empty in the main checkout.
    pub worktree_folder: String,
    /// How many pull requests the session created, and the one state that stands for them (FUG-685).
    pub pull_count: u32,
    pub pull_state: PullState,
}

impl From<SessionRow> for TreeRow {
    fn from(row: SessionRow) -> Self {
        Self {
            vendor: row.vendor().into(),
            state: row.row_state().into(),
            pull_state: row.pull_state().into(),
            pull_count: row.pull_count,
            session_id: row.session_id,
            title: row.title,
            model: row.model,
            status_detail: row.status_detail,
            pending_count: row.pending_count,
            closed: row.closed,
            closed_by_error: row.closed_by_error,
            status_line: row.status_line,
            role_name: row.role_name,
            branch: row.branch,
            worktree_folder: folder(&row.worktree_path).to_owned(),
        }
    }
}

/// The last folder of a path, whatever the separator; empty for an empty path.
fn folder(path: &str) -> &str {
    path.split(['/', '\\']).rfind(|part| !part.is_empty()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Lead,
    Member,
    Session,
}

/// One node of the tree: a session, or a team lead with its members.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNode {
    /// Unique in the workspace and stable across reads; fold state is kept by it.
    pub key: String,
    pub kind: NodeKind,
    pub session: Option<TreeRow>,
    pub children: Vec<TreeNode>,
    pub member_count: u32,
    pub combined: Option<RowState>,
}

impl TreeNode {
    /// Adds `node` to `out`; of a branch row, only what stands under it.
    fn add_from_pb(node: SessionTreeNode, out: &mut Vec<Self>) {
        let kind = match node.kind() {
            SessionTreeNodeKind::Branch => return node.children.into_iter().for_each(|child| Self::add_from_pb(child, out)),
            SessionTreeNodeKind::Lead => NodeKind::Lead,
            SessionTreeNodeKind::Member => NodeKind::Member,
            SessionTreeNodeKind::Session => NodeKind::Session,
            // A node of a kind this client does not know is skipped, not guessed.
            SessionTreeNodeKind::Unspecified => return,
        };
        let combined = node.combined().into();
        out.push(Self {
            key: node.key,
            kind,
            session: node.session.map(TreeRow::from),
            children: Self::from_pb(node.children),
            member_count: node.member_count,
            combined: (combined != RowState::Unknown).then_some(combined),
        });
    }

    fn from_pb(nodes: Vec<SessionTreeNode>) -> Vec<Self> {
        let mut out = Vec::new();
        nodes.into_iter().for_each(|node| Self::add_from_pb(node, &mut out));
        out
    }
}

/// One workspace's sidebar: the newest sessions, open and closed together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionTree {
    pub open: Vec<TreeNode>,
    /// How many of `open`, from the start, stand above "Show more"; the rest are older ones listed below it.
    pub rows_above: u32,
    /// The sessions behind "Show more".
    pub remaining: u32,
    /// Why no session can start in this workspace, in the host's words; empty when one can.
    pub new_session_blocked: String,
    /// How far down the list reaches, to send back (FUG-690); empty while filtering.
    pub shown_floor: String,
    /// The session to open the app on in this workspace, the same under every view, and whether it is at work; empty
    /// while filtering, with none, or from a host that does not say.
    pub start_session_id: String,
    pub start_at_work: bool,
    /// The `vendor-sessions` and `interaction` topic sequences the tree was read after.
    pub sequence: u64,
    pub interaction_sequence: u64,
}

impl From<ListSessionTreeResponse> for SessionTree {
    fn from(r: ListSessionTreeResponse) -> Self {
        // The boundary counts the nodes kept: one this client does not know is not above "Show more" either.
        let mut open = r.open;
        let below = open.split_off(open.len().min(r.rows_above as usize));
        let mut open = TreeNode::from_pb(open);
        let rows_above = u32::try_from(open.len()).unwrap_or(u32::MAX);
        open.extend(TreeNode::from_pb(below));
        Self {
            open,
            rows_above,
            remaining: r.remaining,
            new_session_blocked: r.new_session_blocked,
            shown_floor: r.shown_floor,
            start_session_id: r.start_session_id,
            start_at_work: r.start_at_work,
            sequence: r.sequence,
            interaction_sequence: r.interaction_sequence,
        }
    }
}

/// What a client asks for one workspace. The lists and the query are cut to the host's limits, so a long
/// history of opened sessions never makes the call refuse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeRequest {
    pub workspace_id: String,
    pub query: String,
    pub filtering: bool,
    pub pinned: Vec<String>,
    /// "Show more": this many hidden sessions past the floor join the list; zero otherwise.
    pub shown_rows: u32,
    pub shown_floor: String,
    /// The order and the activity filter (FUG-693), and where the person's day started, for "Today".
    pub view: SidebarView,
    pub day_start_ms: i64,
    /// Which filter and view this was asked under. It stays here: the answer says it back.
    pub asked: u64,
}

impl TreeRequest {
    pub(crate) fn into_pb(self) -> ListSessionTreeRequest {
        let mut query = self.query;
        if query.len() > MAX_QUERY_BYTES {
            let mut end = MAX_QUERY_BYTES;
            while !query.is_char_boundary(end) {
                end -= 1;
            }
            query.truncate(end);
        }
        // The newest ids are the ones at the end; keep those.
        let newest = |mut ids: Vec<String>| {
            let excess = ids.len().saturating_sub(MAX_IDS);
            ids.drain(..excess);
            ids
        };
        let sort = match self.view.order {
            SessionOrder::Created => SessionSort::Unspecified,
            SessionOrder::Activity => SessionSort::Activity,
            SessionOrder::Name => SessionSort::Name,
        };
        let today = self.view.recency == Recency::Today;
        ListSessionTreeRequest {
            workspace_id: self.workspace_id,
            query,
            filtering: self.filtering,
            sort: sort as i32,
            active_within_days: self.view.recency.days(),
            active_since_unix_ms: if today { self.day_start_ms } else { 0 },
            pinned_session_ids: newest(self.pinned),
            shown_rows: self.shown_rows,
            shown_floor: self.shown_floor,
            ..Default::default()
        }
    }
}

/// What the tree link tells the UI. `seq` is the number the call took when it started: a later call has a
/// higher one, so the store can drop an answer that arrives after a newer one.
#[derive(Debug)]
pub enum TreeUpdate {
    /// A topic says the tree may have changed (`vendor-sessions`, `interaction` or `workspaces`): read again.
    /// `workspaces` is set by the `workspaces` topic: the workspace list may have moved as well. `interaction` is set by the
    /// `interaction` topic: the pending approvals are read again too (FUG-416).
    Signal {
        workspaces: bool,
        interaction: bool,
    },
    /// The host says the pull requests of a session changed, or a message that may have said so was lost.
    PullsChanged,
    Workspaces {
        seq: u64,
        result: Result<Vec<Workspace>, RpcFailure>,
    },
    Tree {
        /// `TreeRequest::asked` of the read.
        asked: u64,
        seq: u64,
        workspace_id: String,
        result: Result<Box<SessionTree>, RpcFailure>,
    },
    /// A read of Quick Open's search: it is not the sidebar's tree.
    Search {
        seq: u64,
        workspace_id: String,
        result: Result<Box<SessionTree>, RpcFailure>,
    },
    Pulls {
        seq: u64,
        session_id: String,
        result: Result<Box<SessionPulls>, RpcFailure>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_cut_to_the_hosts_limits_keeping_the_newest_ids() {
        let ids: Vec<String> = (0..300).map(|i| format!("s{i}")).collect();
        let request = TreeRequest { query: "é".repeat(200), pinned: ids, ..Default::default() }.into_pb();
        assert!(request.query.len() <= MAX_QUERY_BYTES && request.query.chars().all(|c| c == 'é'));
        assert_eq!(request.pinned_session_ids.len(), MAX_IDS);
        assert_eq!(request.pinned_session_ids.last().map(String::as_str), Some("s299"));
    }

    #[test]
    fn a_request_says_the_view_and_names_the_day_only_for_today() {
        let asked = |order, recency| {
            let view = SidebarView { order, recency };
            let pb = TreeRequest { view, day_start_ms: 42, ..Default::default() }.into_pb();
            (pb.sort, pb.active_within_days, pb.active_since_unix_ms)
        };
        assert_eq!(asked(SessionOrder::Created, Recency::All), (0, 0, 0));
        assert_eq!(asked(SessionOrder::Activity, Recency::Today), (SessionSort::Activity as i32, 0, 42));
        assert_eq!(asked(SessionOrder::Name, Recency::Week), (SessionSort::Name as i32, 7, 0));
        assert_eq!(asked(SessionOrder::Created, Recency::Month), (0, 30, 0));
    }

    #[test]
    fn a_node_of_an_unknown_kind_is_skipped_and_its_state_is_the_hosts() {
        let known = SessionTreeNode {
            key: "l:a".into(),
            kind: SessionTreeNodeKind::Lead as i32,
            combined: SessionRowState::Running as i32,
            ..Default::default()
        };
        let unknown = SessionTreeNode { key: "x".into(), kind: 99, ..Default::default() };
        let below = SessionTreeNode { key: "l:b".into(), ..known.clone() };
        let tree: SessionTree =
            ListSessionTreeResponse { open: vec![unknown, known, below], rows_above: 2, remaining: 3, ..Default::default() }.into();
        assert_eq!(tree.open.len(), 2);
        assert_eq!((tree.open[0].kind, tree.open[0].combined), (NodeKind::Lead, Some(RowState::Running)));
        assert_eq!((tree.rows_above, tree.remaining), (1, 3));
    }

    fn pb_node(key: &str, kind: SessionTreeNodeKind, children: Vec<SessionTreeNode>) -> SessionTreeNode {
        SessionTreeNode { key: key.into(), kind: kind as i32, children, ..Default::default() }
    }

    #[test]
    fn a_branch_row_of_an_older_host_is_dropped_and_its_sessions_keep_their_places() {
        use SessionTreeNodeKind::{Branch, Lead, Member, Session};
        let team = pb_node("l:a", Lead, vec![pb_node("s:m", Member, vec![])]);
        let branch = pb_node("b:feat", Branch, vec![team, pb_node("s:b", Session, vec![])]);
        let empty = pb_node("b:gone", Branch, vec![]);
        let open = vec![branch, empty, pb_node("s:c", Session, vec![])];
        let tree: SessionTree = ListSessionTreeResponse { open, ..Default::default() }.into();
        let keys: Vec<_> = tree.open.iter().map(|node| node.key.as_str()).collect();
        assert_eq!(keys, ["l:a", "s:b", "s:c"]);
        assert_eq!(tree.open[0].children.iter().map(|node| node.key.as_str()).collect::<Vec<_>>(), ["s:m"]);
    }

    #[test]
    fn a_row_carries_its_branch_and_the_last_folder_of_its_worktree() {
        let row = |branch: &str, worktree: &str| {
            let row = TreeRow::from(SessionRow { branch: branch.into(), worktree_path: worktree.into(), ..Default::default() });
            (row.branch, row.worktree_folder)
        };
        assert_eq!(row("feat", "/trees/feat-1/"), ("feat".to_owned(), "feat-1".to_owned()));
        assert_eq!(row("feat", "C:\\trees\\feat-2"), ("feat".to_owned(), "feat-2".to_owned()));
        assert_eq!(row("main", ""), ("main".to_owned(), String::new()));
    }
}
