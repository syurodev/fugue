//! Made-up pull requests of the demo's sessions (FUG-685): a row with none, with one and with several, in every state.

use std::collections::HashMap;

use fugue_store::{PullRequest, PullState, SessionPulls, SessionTree, TreeNode, TreeRow};

fn pull(number: u32, state: PullState, title: &str, additions: u32, deletions: u32) -> PullRequest {
    PullRequest { repo: "syurodev/fugue".into(), number, title: title.into(), state, additions, deletions }
}

/// By session, the last linked first.
pub fn pulls() -> HashMap<String, SessionPulls> {
    use PullState::{Closed, Draft, Merged, Open, Unknown};
    let many = (0..12u32).map(|n| pull(612 - n, Merged, "Port one more module to the Rust host, with its contract tests", 40 + n, n));
    let lists = [
        (
            "sess-claude-frame",
            vec![
                pull(644, Open, "feat: show a session's pull requests on its row", 1119, 75),
                pull(641, Draft, "wip: keep the frame's slots when the window is narrow", 64, 12),
                pull(630, Merged, "fix: keep the right edge of a code block", 9, 4),
                pull(628, Closed, "An approach that was dropped", 310, 2),
                pull(627, Unknown, "", 0, 0),
            ],
        ),
        ("sess-codex-ipc", vec![pull(719, Merged, "feat: list sessions by creation date without branch groups", 402, 388)]),
        ("sess-gemini-tokens", many.collect()),
        ("sess-team-lead", vec![pull(701, Draft, "feat: resumable billing export", 210, 18)]),
        ("sess-closed-palette", vec![pull(588, Closed, "Rank the palette by recency", 77, 30)]),
    ];
    lists.into_iter().map(|(id, pulls)| (id.to_owned(), SessionPulls { pulls, ..Default::default() })).collect()
}

/// The count and summary of a row, as the host gives them: open wins over draft, then merged, then closed.
fn sum(row: &mut TreeRow, all: &HashMap<String, SessionPulls>) {
    let Some(found) = all.get(&row.session_id) else { return };
    row.pull_count = u32::try_from(found.pulls.len()).unwrap_or(0);
    let order = [PullState::Open, PullState::Draft, PullState::Merged, PullState::Closed];
    row.pull_state = order.into_iter().find(|state| found.pulls.iter().any(|p| p.state == *state)).unwrap_or_default();
}

fn node(node: &mut TreeNode, all: &HashMap<String, SessionPulls>) {
    if let Some(row) = &mut node.session {
        sum(row, all);
    }
    node.children.iter_mut().for_each(|child| self::node(child, all));
}

/// Marks the rows of a tree with their pull requests.
pub fn mark(tree: &mut SessionTree) {
    let all = pulls();
    tree.open.iter_mut().for_each(|n| node(n, &all));
    tree.closed.iter_mut().for_each(|row| sum(row, &all));
}
