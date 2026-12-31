//! Adaptive batch sizing, row cell staging, and single-batch portal fetching for `session/cursor.rs`
//! (FUG-672 part 3b, PR #780 items 5, 6, 7).

use std::sync::PoisonError;

use crate::pg::query::{NextRow, StatementError};
use crate::pg::stream::StreamedRow;
use crate::session::actor::SessionActor;
use crate::session::cells::CellKey;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::cursor::OpenCursor;
use crate::session::types::{CURSOR_BATCH_INITIAL, CURSOR_BATCH_MAX_ROWS, DEFAULT_PAGE_ROWS, MAX_PAGE_BYTES, MAX_PAGE_ROWS};

/// Sizes the next `Execute(n)` batch from rows already observed (PR #780 item 5): starts small
/// (`CURSOR_BATCH_INITIAL`), doubles each batch up to `CURSOR_BATCH_MAX_ROWS`, and never asks for
/// more than `need` rows or more than the remaining page bytes divided by the running average row size.
pub(super) fn adaptive_batch_rows(cur: &OpenCursor, need: usize, rem_bytes: usize) -> usize {
    if cur.seen_rows == 0 {
        return need.min(CURSOR_BATCH_INITIAL).clamp(1, CURSOR_BATCH_MAX_ROWS);
    }
    let avg_row = usize::try_from((cur.seen_bytes / cur.seen_rows).max(16)).unwrap_or(MAX_PAGE_BYTES);
    let by_bytes = (rem_bytes / avg_row).max(1);
    let grow = cur.last_batch.saturating_mul(2).clamp(CURSOR_BATCH_INITIAL, CURSOR_BATCH_MAX_ROWS);
    need.min(by_bytes).min(grow).clamp(1, CURSOR_BATCH_MAX_ROWS)
}

pub(super) fn clamp_page_rows(page_rows: usize) -> usize {
    if page_rows == 0 {
        DEFAULT_PAGE_ROWS
    } else {
        page_rows.min(MAX_PAGE_ROWS)
    }
}

/// Stages any retained truncated cells of `row` immediately into `actor.cells` so newer rows
/// in the same page can evict older rows within the 64 MiB session quota (PR #780 item 7).
pub(super) fn stage_row_cells(actor: &SessionActor, query_id: &str, result_index: u32, row_idx: u64, row: &mut StreamedRow) {
    if !row.retained.is_empty() {
        let mut cells = actor.cells.lock().unwrap_or_else(PoisonError::into_inner);
        for (col_idx, rc) in row.retained.drain(..) {
            let key =
                CellKey { query_id: query_id.to_owned(), result_index, row: row_idx, column: u32::try_from(col_idx).unwrap_or(u32::MAX) };
            cells.push_staging(key, rc);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn fetch_one_batch(
    actor: &mut SessionActor,
    target: &CancelTarget,
    cur: &mut OpenCursor,
    ctrl: &mut RunControl<'_>,
    password: &[u8],
    policy: CancelPolicy,
    batch_size: i32,
    next_row_base: u64,
    first_empty: bool,
    first_budget: usize,
    extra_budget: usize,
) -> Result<(Vec<StreamedRow>, bool), (StatementError, bool)> {
    let send_fut = cur.reader.send_execute_batch(&mut actor.stream, batch_size);
    match drive_io(target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, send_fut, false, policy).await
    {
        DriveOutcome::Done(Ok(())) => {}
        DriveOutcome::Done(Err(_)) => return Err((cur.reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
        DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
    }

    let mut rows = Vec::new();
    let mut received = 0usize;
    let mut hit_oversized = false;
    let cell_store = Some(&actor.cells);
    let max_expected = usize::try_from(batch_size).unwrap_or(0);
    loop {
        let row_budget = if hit_oversized {
            None
        } else if first_empty && rows.is_empty() {
            Some(first_budget)
        } else {
            Some(extra_budget)
        };
        let next_fut = cur.reader.next_batch_row(
            &mut actor.stream,
            &mut actor.state,
            password,
            row_budget,
            if hit_oversized { None } else { cell_store },
        );
        match drive_io(target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, next_fut, false, policy)
            .await
        {
            DriveOutcome::Done(Ok(NextRow::Row(mut row))) => {
                received = received.saturating_add(1);
                if max_expected > 0 && received > max_expected {
                    return Err((StatementError::unreachable(), true));
                }
                let row_idx = next_row_base.saturating_add(rows.len() as u64);
                stage_row_cells(actor, &cur.query_id, cur.result_index, row_idx, &mut row);
                rows.push(row);
            }
            DriveOutcome::Done(Ok(NextRow::Oversized)) => {
                received = received.saturating_add(1);
                if max_expected > 0 && received > max_expected {
                    return Err((StatementError::unreachable(), true));
                }
                hit_oversized = true;
            }
            DriveOutcome::Done(Ok(NextRow::Suspended | NextRow::End)) => break,
            DriveOutcome::Done(Err(_)) => return Err((cur.reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
            DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
        }
    }
    Ok((rows, hit_oversized))
}
