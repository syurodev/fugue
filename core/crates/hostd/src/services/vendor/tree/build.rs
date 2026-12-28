//! The filters, the order and the pages of one workspace's sidebar.

use std::collections::HashSet;

use fugue_proto::generated::fugue::vendors::v1 as pb;

use super::order;
use super::rows::{Row, Status};

/// How many sessions a list shows before anything asks for more.
pub(super) const PAGE: usize = 10;

pub(super) struct Tree {
    pub(super) open: Vec<pb::SessionTreeNode>,
    /// How many of `open` stand above "Show more"; the rest are older ones listed below it.
    pub(super) rows_above: u32,
    /// The sessions behind "Show more", those between the rows below it included.
    pub(super) remaining: u32,
    /// What a client sends back so that its list does not shrink; empty while a filter is typed.
    pub(super) shown_floor: String,
    /// The session the app would open on in this workspace and whether it is at work, whatever the
    /// view: empty while a filter is typed or with no session.
    pub(super) start: (String, bool),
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
    // The words the row shows, without the age: an idle one shows none.
    let said = match row.status {
        _ if row.wire.closed_by_error => "failed",
        Status::Ready => "",
        _ => &row.wire.status_line,
    };
    let fields = [row.wire.title.as_str(), &row.wire.branch, vendor, &row.wire.model, said];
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

/// How many of `rows`, from the first, stand above "Show more": a page, never less than down to
/// the client's floor, so a new session does not push one behind it, and then as far as the
/// `shown_rows` hidden sessions "Show more" asks for. One listed below does not count towards them,
/// so that every press shows something new.
fn above(rows: &[Row], request: &pb::ListSessionTreeRequest, listed_anyway: impl Fn(&Row) -> bool) -> usize {
    let floor = request.shown_floor.as_str();
    let reached = if floor.is_empty() { 0 } else { rows.partition_point(|row| row.cursor.as_str() >= floor) };
    let mut above = PAGE.max(reached).min(rows.len());
    let mut more = request.shown_rows;
    while more > 0 && above < rows.len() {
        if !listed_anyway(&rows[above]) {
            more -= 1;
        }
        above += 1;
    }
    above
}

/// The session to open on, of rows newest created first: the first that runs or asks for something,
/// else the newest.
fn start(rows: &[Row]) -> (String, bool) {
    let at_work = rows.iter().find(|row| row.status != Status::Ready && !row.wire.closed);
    let chosen = at_work.or_else(|| rows.first());
    (chosen.map(|row| row.wire.session_id.clone()).unwrap_or_default(), at_work.is_some())
}

/// One list, open and closed sessions together: `rows` come newest created first and are put in the
/// order asked for, so that by creation a session keeps its place when it closes. A text filter
/// lists every match, whatever its age. Without one the activity filter lets through what was active
/// since its bound, what is at work and what is pinned; of those the list is as far as [`above`]
/// says and, below "Show more", the ones that are not idle, pinned or failed lately. A client pins
/// what it has listed there, so nothing leaves while it runs.
pub(super) fn tree(mut rows: Vec<Row>, request: &pb::ListSessionTreeRequest, now: jiff::Timestamp) -> Tree {
    let query = request.query.trim().to_lowercase();
    let order = order::of(request);
    if request.filtering || !query.is_empty() {
        rows.retain(|row| query.is_empty() || matches(row, &query));
        order::sort(order, &mut rows);
        let open = rows.into_iter().map(leaf).collect();
        return Tree { open, rows_above: 0, remaining: 0, shown_floor: String::new(), start: Default::default() };
    }
    let start = start(&rows);
    let pinned: HashSet<&str> = request.pinned_session_ids.iter().map(String::as_str).collect();
    if let Some(since) = order::since(request, now) {
        rows.retain(|row| {
            row.active.is_some_and(|at| at >= since) || row.status != Status::Ready || pinned.contains(row.wire.session_id.as_str())
        });
    }
    order::sort(order, &mut rows);
    // What stands below "Show more" however old it is.
    let listed_anyway = |row: &Row| row.status != Status::Ready || row.failed_lately || pinned.contains(row.wire.session_id.as_str());
    let above = above(&rows, request, listed_anyway);
    // The lesser of the two: a floor whose session is gone stays where it was. Never from a row below.
    let last = rows[..above].last().map(|row| row.cursor.as_str());
    let asked = Some(request.shown_floor.as_str()).filter(|floor| !floor.is_empty());
    let shown_floor = [last, asked].into_iter().flatten().min().unwrap_or_default().to_owned();
    let all = rows.len();
    let mut at = 0;
    rows.retain(|row| {
        at += 1;
        at <= above || listed_anyway(row)
    });
    let remaining = count(all - rows.len());
    Tree { open: rows.into_iter().map(leaf).collect(), rows_above: count(above), remaining, shown_floor, start }
}
