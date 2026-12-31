//! Which rows are of the newest turn, and whether anything answers its message yet (FUG-711). Only here are the turn and
//! the kind of an item both known, so a client need not guess them from rows that reach it at their own time.

use std::collections::HashMap;

use super::footer::turn_that_runs;
use super::item::RowItem;
use super::project::{is_hook_notice, Row, ROW_USER};

pub(super) fn mark_turn(rows: &mut [Row], items: &[RowItem], by_id: &HashMap<&str, &RowItem>) {
    let Some(turn) = turn_that_runs(items) else { return };
    let (mut message, mut answered) = (None, false);
    for (at, row) in rows.iter_mut().enumerate() {
        let ids = row.group.as_ref().map_or(std::slice::from_ref(&row.item_id), |group| group.item_ids.as_slice());
        let mut held = ids.iter().filter_map(|id| by_id.get(id.as_str())).peekable();
        row.current_turn = held.peek().is_some_and(|item| item.turn_id == turn);
        // Hooks run before the vendor answers, so a row of nothing else is no answer.
        row.preamble = held.peek().is_some() && held.all(|item| is_hook_notice(item));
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
