//! Static sample content, mirroring `desktop/src/renderer/frame/sampleData.ts`.

use crate::sample_pulls;
use fugue_store::{NodeKind, RowState, SessionTree, TreeNode, TreeRow, VendorKind, Workspace as HostWorkspace};

pub struct Workspace {
    pub id: &'static str,
    pub name: &'static str,
}

pub struct Session {
    pub id: &'static str,
    pub workspace_id: &'static str,
    pub title: &'static str,
    pub status: RowState,
    pub status_detail: Option<&'static str>,
    pub pending_count: usize,
    /// The branch it runs on and the folder of its linked worktree; empty when there is none.
    pub branch: &'static str,
    pub worktree_folder: &'static str,
}

impl Session {
    /// The sidebar's status line: the label, then the detail when there is one.
    pub fn status_line(&self) -> String {
        let label = match self.status {
            RowState::NeedsApproval => "needs you",
            RowState::Ready => "ready",
            RowState::Running => "running",
            _ => "waiting",
        };
        match self.status_detail {
            Some(detail) => format!("{label} · {detail}"),
            None => label.to_string(),
        }
    }
}

pub const WORKSPACES: [Workspace; 3] = [
    Workspace { id: "ws-fugue", name: "fugue-harness" },
    Workspace { id: "ws-desktop", name: "fugue-desktop-e1" },
    Workspace { id: "ws-hostd", name: "fugue-hostd" },
];

pub const SESSIONS: [Session; 4] = [
    Session {
        id: "sess-claude-frame",
        workspace_id: "ws-fugue",
        title: "Claude Sonnet · App Frame",
        status: RowState::Running,
        status_detail: Some("Editing SlotGrid.tsx"),
        pending_count: 1,
        branch: "feat/app-frame",
        worktree_folder: "fugue-frame",
    },
    Session {
        id: "sess-codex-ipc",
        workspace_id: "ws-fugue",
        title: "Codex · Window IPC",
        status: RowState::Ready,
        status_detail: None,
        pending_count: 0,
        branch: "main",
        worktree_folder: "",
    },
    Session {
        id: "sess-gemini-tokens",
        workspace_id: "ws-desktop",
        title: "Gemini · Dark Tokens",
        status: RowState::NeedsApproval,
        status_detail: Some("git push"),
        pending_count: 1,
        branch: "fugue/task/01a26374-0bac-7c1e-9f52-6d0c2b7a11e4",
        worktree_folder: "01a26374-0bac-7c1e-9f52-6d0c2b7a11e4",
    },
    Session {
        id: "sess-claude-host",
        workspace_id: "ws-hostd",
        title: "Claude · Host Reconnect",
        status: RowState::Ready,
        status_detail: None,
        pending_count: 0,
        branch: "",
        worktree_folder: "",
    },
];

pub const ACTIVE_SESSION_ID: &str = "sess-claude-frame";

/// One demo team's members: id suffix, role, vendor, model, state and status line. The words are made up here.
type DemoMember = (&'static str, &'static str, VendorKind, &'static str, RowState, &'static str);

const MEMBERS: [DemoMember; 8] = [
    ("architect", "Architect", VendorKind::Claude, "opus", RowState::Running, "running · Reading the export design"),
    ("implementer", "Implementer", VendorKind::Codex, "gpt", RowState::Running, "running · Editing export_writer.go"),
    ("reviewer", "Reviewer", VendorKind::Agy, "gemini", RowState::NeedsApproval, "needs you · git push"),
    ("tester", "Tester", VendorKind::Claude, "sonnet", RowState::Ready, "ready · 4m"),
    ("docs", "Docs", VendorKind::Claude, "haiku", RowState::Waiting, "waiting · for the reviewer"),
    (
        "migration",
        "Data migration and backfill owner",
        VendorKind::Codex,
        "gpt",
        RowState::Failed,
        "failed · the dry run stopped at row 40",
    ),
    ("release", "Release", VendorKind::Agy, "gemini", RowState::Ready, "ready · 1h"),
    ("support", "Support", VendorKind::Other, "", RowState::Closed, "closed · 2h"),
];

const TEAM_LEAD_ID: &str = "sess-team-lead";

fn row(id: String, title: &str, vendor: VendorKind, model: &str, state: RowState, status_line: &str, role: &str) -> TreeRow {
    TreeRow {
        session_id: id,
        title: title.into(),
        vendor,
        model: model.into(),
        state,
        status_detail: String::new(),
        pending_count: u32::from(state == RowState::NeedsApproval),
        closed: state == RowState::Closed,
        closed_by_error: false,
        status_line: status_line.into(),
        role_name: role.into(),
        branch: String::new(),
        worktree_folder: String::new(),
        pull_count: 0,
        pull_state: Default::default(),
    }
}

fn node(kind: NodeKind, session: TreeRow, children: Vec<TreeNode>) -> TreeNode {
    TreeNode {
        key: format!("s:{}", session.session_id),
        kind,
        member_count: u32::try_from(children.len()).unwrap_or(0),
        combined: (kind == NodeKind::Lead).then_some(RowState::Running),
        session: Some(session),
        children,
    }
}

/// A team lead with its members.
fn team() -> TreeNode {
    let members = MEMBERS
        .iter()
        .map(|&(id, role, vendor, model, state, line)| {
            let id = format!("sess-team-{id}");
            node(NodeKind::Member, row(id, role, vendor, model, state, line, role), Vec::new())
        })
        .collect();
    let title = "Ship the billing export with a resumable writer";
    let lead = row(TEAM_LEAD_ID.into(), title, VendorKind::Claude, "opus", RowState::Running, "running", "");
    node(NodeKind::Lead, lead, members)
}

/// The closed sessions of the first workspace, newest created first. The last [`OLDER`] are older than the list shows:
/// they wait behind "Show more" until it is pressed or a filter finds them.
fn closed() -> Vec<TreeNode> {
    let closed = |id: &str, title: &str, line: &str| {
        node(NodeKind::Session, row(id.into(), title, VendorKind::Claude, "opus", RowState::Closed, line, ""), Vec::new())
    };
    vec![
        closed("sess-closed-palette", "Command palette ranking", "closed · 2h"),
        closed("sess-closed-diff", "Diff viewer for large files", "closed · 1d"),
        closed("sess-closed-vault", "Vault unlock screen", "closed · 4d"),
        closed("sess-closed-keychain", "Keychain migration notes", "closed · 9d"),
        closed("sess-closed-updates", "Signed update channel", "closed · 12d"),
        closed("sess-closed-logs", "Redact tokens in host logs", "closed · 21d"),
    ]
}

/// How many of the closed sample sessions are older than the list shows.
const OLDER: u32 = 3;

/// A lone sample session as the host would answer it.
fn lone(s: &Session) -> TreeNode {
    let mut session = row(s.id.into(), s.title, VendorKind::Other, "", s.status, &s.status_line(), "");
    session.status_detail = s.status_detail.unwrap_or_default().into();
    session.pending_count = u32::try_from(s.pending_count).unwrap_or(0);
    session.branch = s.branch.into();
    session.worktree_folder = s.worktree_folder.into();
    node(NodeKind::Session, session, Vec::new())
}

/// The FUG-379 sample as the host would answer it: three workspaces, four lone sessions, a team and six closed
/// sessions among those of the first, in the order of their creation.
pub fn workspaces() -> Vec<(HostWorkspace, SessionTree)> {
    WORKSPACES
        .iter()
        .map(|w| {
            let mut open: Vec<TreeNode> = SESSIONS.iter().filter(|s| s.workspace_id == w.id).map(lone).collect();
            let mut remaining = 0;
            if w.id == WORKSPACES[0].id {
                let mut closed = closed().into_iter();
                // Newest first: one closed between the two open ones, one more, then the team and the older ones.
                for (at, row) in [1, 3].into_iter().zip(closed.by_ref().take(2)) {
                    open.insert(at, row);
                }
                open.push(team());
                open.extend(closed);
                remaining = OLDER;
            }
            let mut tree = SessionTree { open, remaining, ..SessionTree::default() };
            sample_pulls::mark(&mut tree);
            (HostWorkspace { id: w.id.into(), name: w.name.into() }, tree)
        })
        .collect()
}
