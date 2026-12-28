//! One session as the sidebar draws it. Everything that carries meaning is decided here, so a
//! client only renders it.

use std::collections::HashMap;
use std::time::Duration;

use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_vendorstore::PullSummary;

use super::super::view::View;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Ready,
    Running,
    NeedsApproval,
    Waiting,
}

impl Status {
    /// The word the filter matches.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Running => "running",
            Self::NeedsApproval => "needs_approval",
            Self::Waiting => "waiting",
        }
    }

    /// The word on a row's second line.
    fn label(self) -> &'static str {
        match self {
            Self::NeedsApproval => "needs you",
            other => other.word(),
        }
    }
}

/// A row and what the filter and the pages read of it.
pub(super) struct Row {
    pub(super) wire: pb::SessionRow,
    pub(super) status: Status,
    /// Closed by a failure of the vendor or the actor within [`FAILURE_HELD`].
    pub(super) failed_lately: bool,
    /// The place of the row in the order, as [`cursor`] writes it.
    pub(super) cursor: String,
}

/// A session's place among all sessions as a string that sorts the same way, the older the less: the
/// time of its creation in a fixed width, then its id. A session with no usable time is the oldest.
fn cursor(created: Option<jiff::Timestamp>, session_id: &str) -> String {
    // One above the nanoseconds since 1970, so that no time is less than every time.
    let at = created.map_or(0, |at| u128::try_from(at.as_nanosecond()).unwrap_or_default() + 1);
    format!("{at:039}/{session_id}")
}

fn waiting_detail(reason: &str) -> &str {
    match reason {
        "vault_locked" => "vault locked",
        "quota" => "quota reached",
        "capacity" => "at capacity",
        other => other,
    }
}

/// A pending request wins, since it needs the user; then the session's own state.
fn status(view: &View, pending: u32) -> (Status, String) {
    match pending {
        0 => {}
        1 => return (Status::NeedsApproval, "1 request".to_owned()),
        more => return (Status::NeedsApproval, format!("{more} requests")),
    }
    match view.state.as_str() {
        "running" => (Status::Running, String::new()),
        "starting" => (Status::Running, "starting".to_owned()),
        "awaiting_approval" => (Status::NeedsApproval, String::new()),
        "waiting" => (Status::Waiting, waiting_detail(&view.waiting_reason).to_owned()),
        "closed" => (Status::Ready, String::new()),
        "detached" => (Status::Ready, "detached".to_owned()),
        // A session between turns still works while subagents run detached from it (FUG-238).
        _ if view.background_agents > 0 => (Status::Running, format!("{} in background", view.background_agents)),
        _ => (Status::Ready, String::new()),
    }
}

/// The vendor or the actor failed.
fn failed(view: &View) -> bool {
    matches!(view.close_reason.as_str(), "vendor_exit" | "actor_failure")
}

/// A close the user should look at: a failure, or the session cannot resume and the host says why.
/// The other closes are quiet.
fn closed_by_error(view: &View) -> bool {
    failed(view) || (!view.resumable && !view.resume_block.is_empty())
}

/// The vendor's title as plain text; with none yet, the vendor and the root it runs in.
fn title(view: &View) -> String {
    if !view.title.is_empty() {
        return view.title.clone();
    }
    let label = match view.vendor.as_str() {
        "claude" => "Claude",
        "codex" => "Codex",
        "agy" => "Antigravity",
        _ => "Session",
    };
    match view.root_name.as_str() {
        "" => label.to_owned(),
        root => format!("{label} \u{b7} {root}"),
    }
}

/// How long ago, in one unit: now, 5m, 2h, 3d.
fn age(since: Duration) -> String {
    match since.as_secs() {
        0..60 => "now".to_owned(),
        seconds @ 60..3600 => format!("{}m", seconds / 60),
        seconds @ 3600..86400 => format!("{}h", seconds / 3600),
        seconds => format!("{}d", seconds / 86400),
    }
}

/// The second line of a row: the state, and how long ago an idle or closed session was last
/// active.
fn status_line(closed: bool, status: Status, detail: &str, age: &str) -> String {
    let join = |head: &str, tail: &str| if tail.is_empty() { head.to_owned() } else { format!("{head} \u{b7} {tail}") };
    match () {
        () if closed => join("closed", age),
        () if !detail.is_empty() => join(status.label(), detail),
        () if status == Status::Ready => join(status.label(), age),
        () => status.label().to_owned(),
    }
}

fn status_wire(status: Status) -> pb::SessionStatus {
    match status {
        Status::Ready => pb::SessionStatus::SESSION_STATUS_READY,
        Status::Running => pb::SessionStatus::SESSION_STATUS_RUNNING,
        Status::NeedsApproval => pb::SessionStatus::SESSION_STATUS_NEEDS_APPROVAL,
        Status::Waiting => pb::SessionStatus::SESSION_STATUS_WAITING,
    }
}

fn row_state(status: Status, closed: bool, by_error: bool) -> pb::SessionRowState {
    match (closed, by_error) {
        (true, true) => pb::SessionRowState::SESSION_ROW_STATE_FAILED,
        (true, false) => pb::SessionRowState::SESSION_ROW_STATE_CLOSED,
        _ => match status {
            Status::Ready => pb::SessionRowState::SESSION_ROW_STATE_READY,
            Status::Running => pb::SessionRowState::SESSION_ROW_STATE_RUNNING,
            Status::NeedsApproval => pb::SessionRowState::SESSION_ROW_STATE_NEEDS_APPROVAL,
            Status::Waiting => pb::SessionRowState::SESSION_ROW_STATE_WAITING,
        },
    }
}

/// How long a failure holds its row in the list, opened or not; after that it pages like any closed session.
const FAILURE_HELD: Duration = Duration::from_secs(7 * 86400);

fn row(view: View, pending: u32, now: jiff::Timestamp, cursor: String) -> Row {
    let (status, detail) = status(&view, pending);
    let closed = view.state == "closed";
    let by_error = closed && closed_by_error(&view);
    let updated = view.updated_at.parse::<jiff::Timestamp>().ok();
    // A time ahead of the clock is "now".
    let idle = updated.map(|at| Duration::try_from(now.duration_since(at)).unwrap_or_default());
    // No close time is stored: it is the time the status line shows.
    let failed_lately = closed && failed(&view) && idle.is_some_and(|idle| idle <= FAILURE_HELD);
    let since = idle.map(age);
    let wire = pb::SessionRow {
        title: title(&view),
        vendor: view.proto().vendor,
        status: status_wire(status).into(),
        status_line: status_line(closed, status, &detail, since.as_deref().unwrap_or_default()),
        status_detail: detail,
        pending_count: pending,
        closed,
        closed_by_error: by_error,
        row_state: row_state(status, closed, by_error).into(),
        session_id: view.session_id,
        workspace_id: view.workspace_id,
        model: view.model,
        updated_at: view.updated_at,
        branch: view.branch,
        worktree_path: view.worktree_path,
        ..Default::default()
    };
    Row { wire, status, failed_lately, cursor }
}

/// Puts on the row what stands for the pull requests its session created (FUG-685).
pub(super) fn with_pulls(row: &mut Row, pulls: Option<&PullSummary>) {
    let Some(pulls) = pulls else { return };
    row.wire.pull_count = pulls.count;
    row.wire.pull_state = pull_state_wire(&pulls.state).into();
}

/// The state of a pull request as the store names it, on the wire.
pub(crate) fn pull_state_wire(state: &str) -> pb::SessionPullState {
    match state {
        "open" => pb::SessionPullState::SESSION_PULL_STATE_OPEN,
        "draft" => pb::SessionPullState::SESSION_PULL_STATE_DRAFT,
        "merged" => pb::SessionPullState::SESSION_PULL_STATE_MERGED,
        "closed" => pb::SessionPullState::SESSION_PULL_STATE_CLOSED,
        _ => pb::SessionPullState::SESSION_PULL_STATE_UNSPECIFIED,
    }
}

/// The rows newest created first, the session id telling apart those of one moment, so a session
/// keeps its place whatever it does (FUG-685, FUG-690; the Go host orders by activity). One with no
/// usable time sorts last.
pub(super) fn rows(views: Vec<View>, pending: &HashMap<String, u32>, now: jiff::Timestamp) -> Vec<Row> {
    // Parsed, not compared as text: a time with no fraction would sort after one with it.
    let mut placed: Vec<(String, View)> =
        views.into_iter().map(|view| (cursor(view.created_at.parse().ok(), &view.session_id), view)).collect();
    placed.sort_by(|a, b| b.0.cmp(&a.0));
    placed
        .into_iter()
        .map(|(cursor, view)| {
            let waiting = pending.get(&view.session_id).copied().unwrap_or_default();
            row(view, waiting, now, cursor)
        })
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/vendor_tree.rs"]
mod tests;
