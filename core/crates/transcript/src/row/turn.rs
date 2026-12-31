//! Which rows are of the newest turn, and whether anything answers its message yet (FUG-711). Only here are the turn and
//! the kind of an item both known, so a client need not guess them from rows that reach it at their own time.

use std::collections::HashMap;

use super::footer::turn_that_runs;
use super::item::RowItem;
use super::kinds::is_invisible;
use super::project::{is_hook_notice, Row, ROW_USER};
use crate::item::Kind;

fn held<'a>(row: &'a Row, by_id: &'a HashMap<&str, &'a RowItem>) -> impl Iterator<Item = &'a &'a RowItem> {
    let ids = row.group.as_ref().map_or(std::slice::from_ref(&row.item_id), |group| group.item_ids.as_slice());
    ids.iter().filter_map(|id| by_id.get(id.as_str()))
}

/// Hooks run before the vendor answers, so a row of nothing else is no answer. Said of every read: the gap above an
/// answer is the same after paging.
pub(super) fn mark_preamble(rows: &mut [Row], by_id: &HashMap<&str, &RowItem>) {
    for row in rows {
        let preamble = {
            let mut items = held(row, by_id).peekable();
            items.peek().is_some() && items.all(|item| is_hook_notice(item))
        };
        row.preamble = preamble;
    }
}

/// `older` holds the items of the turn that a long one left before the window.
pub(super) fn mark_turn(rows: &mut [Row], items: &[RowItem], older: &[RowItem], by_id: &HashMap<&str, &RowItem>) {
    let Some(turn) = turn_that_runs(items) else { return };
    // A thought is not counted: without its view nothing says whether it is drawn.
    let answers = |item: &RowItem| {
        item.turn_id == turn && !matches!(item.kind, Kind::UserMessage | Kind::Reasoning) && !is_hook_notice(item) && !is_invisible(item)
    };
    let (mut message, mut answered) = (None, older.iter().any(answers));
    for (at, row) in rows.iter_mut().enumerate() {
        let current = held(row, by_id).next().is_some_and(|item| item.turn_id == turn);
        row.current_turn = current;
        if !row.current_turn || row.preamble {
            continue;
        }
        if row.row_type == ROW_USER {
            message = Some(at);
        } else {
            answered = true;
        }
    }
    if let Some(row) = message.filter(|_| !answered).and_then(|at| rows.get_mut(at)) {
        row.unanswered = true;
    }
}
