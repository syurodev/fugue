//! The filter and the pages of one workspace's sidebar.

use std::collections::HashSet;

use fugue_proto::generated::fugue::vendors::v1 as pb;

use super::rows::Row;

/// How many sessions a list shows before anything asks for more.
pub(super) const PAGE: usize = 20;

pub(super) struct Tree {
    pub(super) open: Vec<pb::SessionTreeNode>,
    /// The sessions behind "Show more".
    pub(super) remaining: u32,
    /// What a client sends back so that its list does not shrink; empty while a filter is typed.
    pub(super) shown_floor: String,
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
    // The words the row shows: a closed one says so, and "failed" when its close wants a look.
    let (state, failure) = match row.wire.closed {
        true => ("closed", if row.wire.closed_by_error { "failed" } else { "" }),
        false => (row.status.word(), ""),
    };
    let fields = [row.wire.title.as_str(), &row.wire.branch, vendor, &row.wire.model, state, failure];
    fields.iter().any(|field| field.to_lowercase().contains(query))
}

/// A session directly under its workspace.
fn leaf(row: Row) -> pb::SessionTreeNode {
    pb::SessionTreeNode {
        key: format!("s:{}", row.wire.session_id),
        kind: pb::SessionTreeNodeKind::SESSION_TREE_NODE_KIND_SESSION.into(),
        level: 1,
        session: row.wire.into(),
        ..Default::default()
    }
}

/// How many of `rows`, from the newest, the list shows: a page or what the client asks for, and in
/// any case down to the oldest session that is not closed, failed lately, pinned, or at or above
/// the client's floor.
fn reach(rows: &[Row], request: &pb::ListSessionTreeRequest) -> usize {
    let pinned: HashSet<&str> = request.pinned_session_ids.iter().map(String::as_str).collect();
    let floor = request.shown_floor.as_str();
    let held = |row: &Row| {
        !row.wire.closed
            || row.failed_lately
            || pinned.contains(row.wire.session_id.as_str())
            || (!floor.is_empty() && row.cursor.as_str() >= floor)
    };
    let asked = usize::try_from(request.shown_rows).unwrap_or(usize::MAX).max(PAGE);
    rows.iter().rposition(held).map_or(0, |at| at + 1).max(asked).min(rows.len())
}

/// One list, open and closed sessions together in the order of `rows`: a session keeps its place
/// when it closes. A filter lists every match; without one the list is the newest sessions as far
/// as [`reach`] says.
pub(super) fn tree(mut rows: Vec<Row>, request: &pb::ListSessionTreeRequest) -> Tree {
    let query = request.query.trim().to_lowercase();
    if request.filtering || !query.is_empty() {
        rows.retain(|row| query.is_empty() || matches(row, &query));
        return Tree { open: rows.into_iter().map(leaf).collect(), remaining: 0, shown_floor: String::new() };
    }
    let shown = reach(&rows, request);
    let remaining = count(rows.len() - shown);
    rows.truncate(shown);
    // The older of the two: a floor whose session is gone stays where it was.
    let last = rows.last().map(|row| row.cursor.as_str());
    let asked = Some(request.shown_floor.as_str()).filter(|floor| !floor.is_empty());
    let shown_floor = [last, asked].into_iter().flatten().min().unwrap_or_default().to_owned();
    Tree { open: rows.into_iter().map(leaf).collect(), remaining, shown_floor }
}
