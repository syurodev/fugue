//! Static sample content, mirroring `desktop/src/renderer/frame/sampleData.ts`.

use fugue_store::{Env, GroupVm, SessionVm, Status};

pub struct Workspace {
    pub id: &'static str,
    pub name: &'static str,
    pub branch: &'static str,
    pub env: Env,
}

pub struct Session {
    pub id: &'static str,
    pub workspace_id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub status_detail: Option<&'static str>,
    pub pending_count: usize,
}

impl Session {
    /// The sidebar's status line: the label, then the detail when there is one.
    pub fn status_line(&self) -> String {
        let label = match self.status {
            Status::Ready => "ready",
            Status::Running => "running",
            Status::NeedsApproval => "needs you",
            Status::Waiting => "waiting",
        };
        match self.status_detail {
            Some(detail) => format!("{label} · {detail}"),
            None => label.to_string(),
        }
    }
}

pub const WORKSPACES: [Workspace; 3] = [
    Workspace { id: "ws-fugue", name: "fugue-harness", branch: "main", env: Env::Dev },
    Workspace { id: "ws-desktop", name: "fugue-desktop-e1", branch: "app-frame", env: Env::Stg },
    Workspace { id: "ws-hostd", name: "fugue-hostd", branch: "release/v0.14", env: Env::Prod },
];

pub const SESSIONS: [Session; 4] = [
    Session {
        id: "sess-claude-frame",
        workspace_id: "ws-fugue",
        title: "Claude Sonnet · App Frame",
        status: Status::Running,
        status_detail: Some("Editing SlotGrid.tsx"),
        pending_count: 1,
    },
    Session {
        id: "sess-codex-ipc",
        workspace_id: "ws-fugue",
        title: "Codex · Window IPC",
        status: Status::Ready,
        status_detail: None,
        pending_count: 0,
    },
    Session {
        id: "sess-gemini-tokens",
        workspace_id: "ws-desktop",
        title: "Gemini · Dark Tokens",
        status: Status::NeedsApproval,
        status_detail: Some("git push"),
        pending_count: 1,
    },
    Session {
        id: "sess-claude-host",
        workspace_id: "ws-hostd",
        title: "Claude · Host Reconnect",
        status: Status::Ready,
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

/// The FUG-379 sample: three workspaces, four sessions.
pub fn groups() -> Vec<GroupVm> {
    WORKSPACES
        .iter()
        .map(|w| GroupVm {
            id: w.id.into(),
            name: w.name.into(),
            badge: Some((w.branch.into(), w.env)),
            open: SESSIONS
                .iter()
                .filter(|s| s.workspace_id == w.id)
                .map(|s| SessionVm {
                    id: s.id.into(),
                    title: s.title.into(),
                    status: s.status,
                    status_line: s.status_line().into(),
                    pending_count: s.pending_count,
                })
                .collect(),
            closed: Vec::new(),
        })
        .collect()
}
