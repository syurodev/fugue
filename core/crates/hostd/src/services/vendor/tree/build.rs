//! The filter, the closed fold with its pages, and the open rows of one workspace's sidebar.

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

/// A session directly under its workspace.
fn leaf(row: pb::SessionRow) -> pb::SessionTreeNode {
    pb::SessionTreeNode {
        key: format!("s:{}", row.session_id),
        kind: pb::SessionTreeNodeKind::SESSION_TREE_NODE_KIND_SESSION.into(),
        level: 1,
        session: row.into(),
        ..Default::default()
    }
}

/// The open part keeps every session that is not closed, a failed one the user has not opened and
/// a pinned one; the rest folds. Both parts keep the order of `rows`, with no branch rows
/// (FUG-685).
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
    Tree { open: open.into_iter().map(leaf).collect(), closed, closed_count, closed_remaining: count(remaining) }
}
