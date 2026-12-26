//! The filter, the closed fold with its pages, and the branches of one workspace's rows.

use std::collections::HashSet;

use fugue_proto::generated::fugue::vendors::v1 as pb;

use super::rows::Row;

/// How many closed sessions one step of the fold shows.
const CLOSED_PAGE: usize = 10;
/// More pages than any fold has.
const MAX_PAGES: u32 = 1 << 20;

pub(super) struct Tree {
    pub(super) open: Vec<pb::SessionTreeNode>,
    pub(super) closed: Vec<pb::SessionRow>,
    pub(super) closed_count: u32,
    pub(super) closed_remaining: u32,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn matches(row: &Row, query: &str) -> bool {
    let vendor = match row.wire.vendor.as_known() {
        Some(pb::Vendor::VENDOR_CLAUDE) => "claude",
        Some(pb::Vendor::VENDOR_CODEX) => "codex",
        Some(pb::Vendor::VENDOR_AGY) => "agy",
        _ => "",
    };
    let fields = [row.wire.title.as_str(), &row.wire.branch, vendor, &row.wire.model, row.status.word()];
    fields.iter().any(|field| field.to_lowercase().contains(query))
}

/// The last folder of a path; empty for an empty path.
fn folder(path: &str) -> &str {
    path.split(['/', '\\']).rfind(|part| !part.is_empty()).unwrap_or_default()
}

fn leaf(row: pb::SessionRow, level: u32) -> pb::SessionTreeNode {
    pb::SessionTreeNode {
        key: format!("s:{}", row.session_id),
        kind: pb::SessionTreeNodeKind::SESSION_TREE_NODE_KIND_SESSION.into(),
        level,
        session: row.into(),
        ..Default::default()
    }
}

/// Branches in the order of their newest session, each with its sessions; the sessions with no
/// known branch come last, under no branch row.
fn branches(rows: Vec<pb::SessionRow>) -> Vec<pb::SessionTreeNode> {
    let mut grouped: Vec<pb::SessionTreeNode> = Vec::new();
    let mut ungrouped = Vec::new();
    for row in rows {
        if row.branch.is_empty() {
            ungrouped.push(leaf(row, 1));
            continue;
        }
        let key = match row.worktree_path.as_str() {
            "" => format!("b:{}", row.branch),
            worktree => format!("b:{}@{worktree}", row.branch),
        };
        let at = grouped.iter().position(|node| node.key == key).unwrap_or_else(|| {
            grouped.push(pb::SessionTreeNode {
                key,
                kind: pb::SessionTreeNodeKind::SESSION_TREE_NODE_KIND_BRANCH.into(),
                level: 1,
                branch: row.branch.clone(),
                worktree_folder: folder(&row.worktree_path).to_owned(),
                ..Default::default()
            });
            grouped.len() - 1
        });
        grouped[at].session_count += 1;
        grouped[at].children.push(leaf(row, 2));
    }
    grouped.append(&mut ungrouped);
    grouped
}

/// The open part keeps every session that is not closed, a failed one the user has not opened and
/// a pinned one; the rest folds.
pub(super) fn tree(rows: Vec<Row>, request: &pb::ListSessionTreeRequest) -> Tree {
    let query = request.query.trim().to_lowercase();
    let pinned: HashSet<&str> = request.pinned_session_ids.iter().map(String::as_str).collect();
    let seen: HashSet<&str> = request.seen_session_ids.iter().map(String::as_str).collect();
    let (mut open, mut folded) = (Vec::new(), Vec::new());
    for row in rows.into_iter().filter(|row| query.is_empty() || matches(row, &query)) {
        let id = row.wire.session_id.as_str();
        let unread = row.wire.closed_by_error && !seen.contains(id);
        if request.filtering || !row.wire.closed || unread || pinned.contains(id) {
            open.push(row.wire);
        } else {
            folded.push(row.wire);
        }
    }
    let closed_count = count(folded.len());
    let mut remaining = 0;
    let mut closed = Vec::new();
    if request.closed_expanded {
        let pages = usize::try_from(request.closed_pages.clamp(1, MAX_PAGES)).unwrap_or(1);
        let shown = pages.saturating_mul(CLOSED_PAGE).min(folded.len());
        remaining = folded.len() - shown;
        folded.truncate(shown);
        closed = folded;
    }
    Tree { open: branches(open), closed, closed_count, closed_remaining: count(remaining) }
}
