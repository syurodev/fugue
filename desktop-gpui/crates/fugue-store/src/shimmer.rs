//! Which words of a transcript shimmer while the agent works (FUG-706, ui-kit §3.7), with no GPUI: at most one place,
//! the words that wait for a turn's first row if they are drawn, else the lowest running row, else the last row while it
//! waits for the next one, and none while what says "running" may be untrue.

use std::collections::HashSet;

use fugue_hostlink::SessionInfo;
use gpui::Context;

use crate::composer_model::is_working;
use crate::live_turn::awaits_user;
use crate::row_motion::last_user_row;
use crate::rows_model::RowsState;
use crate::transcript::Transcript;
use crate::{RowDetail, TranscriptRowRecord};

/// The one place that shimmers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Shimmer {
    #[default]
    None,
    /// The words that stand where the first row of a turn, or of a subagent run, will come.
    Words,
    /// The title of the row with this key.
    Row(String),
}

impl Shimmer {
    pub fn is_row(&self, key: &str) -> bool {
        matches!(self, Self::Row(row) if row == key)
    }
}

/// What sweeps in this frame: the shimmering place while its sweep runs, nothing in the rest between two.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lit {
    at: Shimmer,
    sweep: u64,
}

impl Lit {
    pub fn new(at: Shimmer, sweep: Option<u64>) -> Self {
        sweep.map_or_else(Self::default, |sweep| Self { at, sweep })
    }

    pub fn row(&self, key: &str) -> Option<u64> {
        self.at.is_row(key).then_some(self.sweep)
    }

    pub fn words(&self) -> Option<u64> {
        (self.at == Shimmer::Words).then_some(self.sweep)
    }
}

/// Why nothing shimmers: the agent does nothing, or "running" may be stale.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hush {
    /// The turn waits for the user: an approval or a question.
    pub awaiting_user: bool,
    /// The session runs no turn. A row can still say "running": a subagent left in the background after its turn.
    pub idle: bool,
    pub offline: bool,
    pub vault_locked: bool,
}

impl Hush {
    pub fn any(self) -> bool {
        self.awaiting_user || self.idle || self.offline || self.vault_locked
    }

    /// What the session's facts say about its turn; the link and the vault are told apart from them.
    pub(crate) fn of_turn(info: &SessionInfo) -> Self {
        let idle = !(is_working(&info.state) || info.own_turn);
        Self { awaiting_user: awaits_user(info), idle, ..Self::default() }
    }
}

/// Picks the shimmering place among `rows`. `words` says the words that wait for a first row are drawn under them.
/// `before_turn` holds the rows there were when the running turn began; `goes_on` says the turn or the run these rows are
/// of has not ended.
pub fn pick(rows: &RowsState, words: bool, hush: Hush, before_turn: &HashSet<String>, goes_on: bool) -> Shimmer {
    if hush.any() || rows.locked() {
        return Shimmer::None;
    }
    if words {
        return Shimmer::Words;
    }
    let list = rows.rows();
    // An older turn's row can still say "running", of a subagent left in the background: it is not this turn's work.
    // A turn with a footer is over; a row that was there when this turn began and stands above its message is older too.
    let over = list.iter().rposition(|row| !row.footer.is_empty());
    let message = last_user_row(list);
    let older = |at: usize, key: &str| over.is_some_and(|end| at <= end) || message.is_some_and(|m| at < m) && before_turn.contains(key);
    let lowest = list.iter().enumerate().rev().find(|(at, row)| !older(*at, &row.key) && is_working_row(rows, row));
    // Between two tools nothing says "running": the last row goes on until the next one comes. A run's `live` row draws
    // nothing.
    let last = || list.iter().enumerate().rev().find(|(_, row)| row.r#type != "live");
    let waiting = || last().filter(|(at, row)| goes_on && !older(*at, &row.key) && draws_a_sweep(rows, row));
    lowest.or_else(waiting).map_or(Shimmer::None, |(_, row)| Shimmer::Row(row.key.clone()))
}

/// Whether the row's title is one a sweep crosses, done or not: a work group, a thought or a compaction. Never prose or
/// a banner.
fn draws_a_sweep(rows: &RowsState, row: &TranscriptRowRecord) -> bool {
    if row.r#type == "work" {
        return row.group.as_ref().is_some_and(|group| !group.header.is_empty());
    }
    let Some(spec) = rows.item(&row.item_id).map(|item| &item.spec).filter(|spec| !spec.hidden) else { return false };
    match &spec.detail {
        Some(RowDetail::Compacted(c)) => c.phase != "failed" && [&c.label, &c.title, &spec.label].iter().any(|word| !word.is_empty()),
        Some(RowDetail::Reasoning(thought)) => !thought.label.is_empty() || !spec.label.is_empty(),
        _ => row.r#type == "reasoning" && !spec.label.is_empty(),
    }
}

/// Whether the row draws a title for work still going on: a work group, a thought being written, a compaction or any
/// other line of its own that runs.
fn is_working_row(rows: &RowsState, row: &TranscriptRowRecord) -> bool {
    if row.r#type == "work" {
        return row.group.as_ref().is_some_and(|group| group.running && !group.header.is_empty());
    }
    let Some(spec) = rows.item(&row.item_id).map(|item| &item.spec).filter(|spec| !spec.hidden) else { return false };
    let titled = |words: [&str; 2]| words.iter().any(|word| !word.is_empty()) || !spec.label.is_empty();
    match (row.r#type.as_str(), &spec.detail) {
        ("reasoning", Some(RowDetail::Reasoning(thought))) => spec.running && titled([&thought.label, ""]),
        ("reasoning", _) => spec.running && titled(["", ""]),
        ("user" | "assistant", _) => false,
        (_, Some(RowDetail::Compacted(c))) => c.phase == "running" && titled([&c.label, &c.title]),
        _ => false,
    }
}

impl Transcript {
    /// What the host says about the turn: whether one runs and whether it waits for the user. Only a change redraws.
    pub fn set_turn(&mut self, awaiting_user: bool, idle: bool, cx: &mut Context<Self>) {
        if (self.hush.awaiting_user, self.hush.idle) != (awaiting_user, idle) {
            if self.hush.idle && !idle {
                self.before_turn = self.rows().map(|rows| rows.rows().iter().map(|row| row.key.clone()).collect()).unwrap_or_default();
            }
            (self.hush.awaiting_user, self.hush.idle) = (awaiting_user, idle);
            cx.notify();
        }
    }

    /// The first row of a turn takes the place of the words that waited for it, with no fade: from nothing it would
    /// blink.
    pub(crate) fn take_words_place(&mut self) {
        let rows = self.live.as_ref().map_or(&[][..], |live| live.rows.rows());
        let first = last_user_row(rows).and_then(|message| rows.get(message + 1));
        if let Some(row) = first.filter(|_| !self.hush.idle) {
            self.enter.settle(&row.key);
        }
    }

    /// The link to the host is down or back. Only a change redraws.
    pub fn set_offline(&mut self, offline: bool, cx: &mut Context<Self>) {
        if self.hush.offline != offline {
            self.hush.offline = offline;
            cx.notify();
        }
    }

    /// Where the transcript shimmers. `request_pending` says a request of this session waits for an answer.
    pub fn shimmer(&self, request_pending: bool) -> Shimmer {
        let words = self.gap_words().is_some();
        self.rows().map_or(Shimmer::None, |rows| pick(rows, words, self.hush(request_pending), &self.before_turn, true))
    }

    /// Where a subagent run of this session shimmers; a run with no step yet shows words in its `empty` row. A run goes
    /// on after the session's turn has ended, so an idle session does not silence it.
    pub fn run_shimmer(&self, run: &RowsState, request_pending: bool) -> Shimmer {
        let words = run.rows().iter().any(|row| row.r#type == "empty" && row.active);
        // The host ends a run that goes on in its `live` row.
        let goes_on = run.rows().iter().any(|row| row.r#type == "live");
        pick(run, words, Hush { idle: false, ..self.hush(request_pending) }, &HashSet::new(), goes_on)
    }

    fn hush(&self, request_pending: bool) -> Hush {
        let mut hush = self.hush;
        hush.awaiting_user |= request_pending;
        hush.vault_locked |= self.locked();
        hush
    }

    /// The vault locked or unlocked: a pane behind a lock shows nothing as running.
    pub(crate) fn hush_vault(&mut self, locked: bool, cx: &mut Context<Self>) {
        if self.hush.vault_locked != locked {
            self.hush.vault_locked = locked;
            cx.notify();
        }
    }
}

#[cfg(test)]
#[path = "shimmer_tests.rs"]
mod tests;
