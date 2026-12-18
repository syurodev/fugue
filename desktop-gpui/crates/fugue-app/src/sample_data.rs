//! Static sample content, mirroring `desktop/src/renderer/frame/sampleData.ts`.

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
    },
    Session {
        id: "sess-codex-ipc",
        workspace_id: "ws-fugue",
        title: "Codex · Window IPC",
        status: RowState::Ready,
        status_detail: None,
        pending_count: 0,
    },
    Session {
        id: "sess-gemini-tokens",
        workspace_id: "ws-desktop",
        title: "Gemini · Dark Tokens",
        status: RowState::NeedsApproval,
        status_detail: Some("git push"),
        pending_count: 1,
    },
    Session {
        id: "sess-claude-host",
        workspace_id: "ws-hostd",
        title: "Claude · Host Reconnect",
        status: RowState::Ready,
        status_detail: None,
        pending_count: 0,
    },
];

/// The two panes the Electron sample opens with.
pub struct Pane {
    pub icon: PaneIcon,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub body: &'static str,
    /// Relative width; the Electron golden shows the session slot wider than the inbox.
    pub weight: f32,
}

#[derive(Clone, Copy)]
pub enum PaneIcon {
    Session,
    Inbox,
    Accounts,
    Vault,
}

pub const PANES: [Pane; 2] = [
    Pane {
        icon: PaneIcon::Session,
        title: "Claude Sonnet · App Frame",
        subtitle: "fugue-harness",
        body: "Session transcript and composer go here.",
        weight: 1.25,
    },
    Pane { icon: PaneIcon::Inbox, title: "Approvals Inbox", subtitle: "2 pending requests", body: "Approval cards go here.", weight: 1.0 },
];

pub const ACTIVE_SESSION_ID: &str = "sess-claude-frame";
pub const WINDOW_TITLE: &str = "fugue-harness / Claude Sonnet · App Frame";

/// The FUG-379 sample as the host would answer it: three workspaces, four lone sessions.
pub fn workspaces() -> Vec<(HostWorkspace, SessionTree)> {
    WORKSPACES
        .iter()
        .map(|w| {
            let open = SESSIONS
                .iter()
                .filter(|s| s.workspace_id == w.id)
                .map(|s| TreeNode {
                    key: format!("s:{}", s.id),
                    kind: NodeKind::Session,
                    session: Some(TreeRow {
                        session_id: s.id.into(),
                        title: s.title.into(),
                        vendor: VendorKind::Other,
                        model: String::new(),
                        state: s.status,
                        status_detail: s.status_detail.unwrap_or_default().into(),
                        pending_count: u32::try_from(s.pending_count).unwrap_or(0),
                        closed: false,
                        closed_by_error: false,
                        status_line: s.status_line(),
                        role_name: String::new(),
                    }),
                    branch: String::new(),
                    worktree_folder: String::new(),
                    children: Vec::new(),
                    member_count: 0,
                    combined: None,
                    session_count: 0,
                })
                .collect();
            (HostWorkspace { id: w.id.into(), name: w.name.into() }, SessionTree { open, ..SessionTree::default() })
        })
        .collect()
}
