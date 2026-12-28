//! The ES-E01 full-load state (FUG-432), demo only: `FUGUE_DEMO=1 FUGUE_LOAD=full`. Two windows, each a full 3x2 grid of
//! three Session slots, the Inbox, Accounts and the Vault; six sessions in all (the follow cap of the app), one of them a
//! 10,000-item transcript that streams, one ending in a large diff. `measure_full.sh` reads the memory of that state.
//!
//! Purpose: the sample sessions of the load state and the grid each window opens with.
//! Owner: the app crate (FUG-432).
//! Callers: `main.rs` (the sample, the second window) and `frame.rs` (the grid).

use fugue_store::{
    full_load, is_main_window, GridModel, NodeKind, RowState, SessionTree, SlotKind, Split, TreeNode, TreeRow, VendorKind, Workspace,
    LOAD_DIFF_SESSION, LOAD_STREAMING_SESSION,
};

/// The Session slots of one window.
const SESSIONS_PER_WINDOW: usize = 3;
const WORKSPACE: &str = "ws-load";

/// Whether the app opens in the full-load state.
pub fn enabled(demo: bool) -> bool {
    demo && full_load()
}

fn session_id(n: usize) -> String {
    match n {
        0 => LOAD_STREAMING_SESSION.to_owned(),
        1 => LOAD_DIFF_SESSION.to_owned(),
        n => format!("load-s{}", n + 1),
    }
}

/// The six sessions the two windows show, in one workspace.
pub fn workspaces() -> Vec<(Workspace, SessionTree)> {
    let open = (0..2 * SESSIONS_PER_WINDOW)
        .map(|n| {
            let title = format!("Load session {}", n + 1);
            TreeNode {
                key: format!("s:{}", session_id(n)),
                kind: NodeKind::Session,
                session: Some(TreeRow {
                    session_id: session_id(n),
                    status_line: "ready".into(),
                    title,
                    vendor: VendorKind::Other,
                    model: String::new(),
                    state: RowState::Ready,
                    status_detail: String::new(),
                    pending_count: 0,
                    closed: false,
                    closed_by_error: false,
                    role_name: String::new(),
                    branch: String::new(),
                    worktree_folder: String::new(),
                    pull_count: 0,
                    pull_state: Default::default(),
                }),
                children: Vec::new(),
                member_count: 0,
                combined: None,
            }
        })
        .collect();
    vec![(Workspace { id: WORKSPACE.into(), name: "fugue-load".into() }, SessionTree { open, ..SessionTree::default() })]
}

/// The 3x2 grid of a window: three Session slots, the Inbox, Accounts and the Vault. The main window shows sessions 1 to 3,
/// the other windows 4 to 6.
pub fn grid(window_id: &str) -> GridModel {
    let mut grid = GridModel::new();
    let first = grid.active();
    let mut tops = vec![first];
    for _ in 0..2 {
        let last = tops.last().copied().unwrap_or(first);
        if let Some(next) = grid.split(last, Split::Right) {
            tops.push(next);
        }
    }
    let mut cells = Vec::new();
    for top in tops {
        cells.push(top);
        if let Some(below) = grid.split(top, Split::Down) {
            cells.push(below);
        }
    }
    // Reading order is column by column: (top, below) of each column.
    let kinds = [SlotKind::Session, SlotKind::Session, SlotKind::Session, SlotKind::Inbox, SlotKind::Accounts, SlotKind::Vault];
    let offset = if is_main_window(window_id) { 0 } else { SESSIONS_PER_WINDOW };
    let mut shown = 0;
    for (slot, kind) in cells.into_iter().zip(kinds) {
        grid.open_kind(slot, kind);
        if kind == SlotKind::Session {
            grid.set_session(slot, &session_id(offset + shown));
            shown += 1;
        }
    }
    grid.focus(first);
    grid
}
