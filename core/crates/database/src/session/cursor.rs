//! Portal cursor lifecycle, `FetchPage`, retained cell registration, and `Commit`/`Rollback`
//! execution inside the owning `SessionActor` task (FUG-672 part 3b, Rules 1–10).

use std::collections::VecDeque;
use std::sync::PoisonError;
use std::time::SystemTime;

use fugue_sqlclassify::Kind;
use tokio_util::sync::CancellationToken;

use crate::pg::query::{NextRow, PgRowReader, StatementError};
use crate::pg::stream::StreamedRow;
use crate::pg::value::MAX_CELL_BYTES;
use crate::session::actor::SessionActor;
use crate::session::cells::CellKey;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::types::{QueryResult, CURSOR_BATCH_MAX_ROWS, DEFAULT_PAGE_ROWS, MAX_PAGE_BYTES, MAX_PAGE_ROWS, MAX_RUN_RESPONSE_BYTES};

pub(super) const RESPONSE_FIXED_RESERVE: usize = 256 * 1024;
pub(super) const STATEMENT_META_RESERVE: usize = 256;

/// Active unnamed portal cursor for the last Read statement of the latest run.
pub(super) struct OpenCursor {
    pub(super) query_id: String,
    pub(super) result_index: u32,
    pub(super) kind: Kind,
    pub(super) start_offset: u32,
    pub(super) end_offset: u32,
    pub(super) warnings: Vec<String>,
    pub(super) reader: PgRowReader,
    pub(super) held: VecDeque<StreamedRow>,
    pub(super) next_row_index: u64,
    pub(super) last_used: SystemTime,
}

impl OpenCursor {
    pub(super) fn base_result(&self) -> QueryResult {
        QueryResult {
            index: self.result_index,
            kind: self.kind,
            start_offset: self.start_offset,
            end_offset: self.end_offset,
            warnings: self.warnings.clone(),
            columns: self.reader.columns.clone(),
            rows: Vec::new(),
            has_more: false,
            cut: false,
            rows_affected: 0,
            has_rows_affected: false,
            duration_ms: 0,
            notices: Vec::new(),
            error: None,
        }
    }
}

/// Bounds rows requested per `Execute(n)` batch so held rows stay within `MAX_PAGE_BYTES`
/// (or 1 row when a single row's worst-case width exceeds half a page).
pub(super) fn safe_batch_rows(ncols: usize) -> usize {
    let max_row_est = ncols.max(1).saturating_mul(MAX_CELL_BYTES + 24).saturating_add(16);
    (MAX_PAGE_BYTES / max_row_est).clamp(1, CURSOR_BATCH_MAX_ROWS)
}

pub(super) fn clamp_page_rows(page_rows: usize) -> usize {
    if page_rows == 0 {
        DEFAULT_PAGE_ROWS
    } else {
        page_rows.min(MAX_PAGE_ROWS)
    }
}

/// Moves `row.retained` into `actor.cells` for a row being handed out in a page.
pub(super) fn store_row_cells(
    actor: &SessionActor,
    query_id: &str,
    result_index: u32,
    row_idx: u64,
    row: StreamedRow,
) -> Vec<crate::pg::value::DbValue> {
    if !row.retained.is_empty() {
        let mut cells = actor.cells.lock().unwrap_or_else(PoisonError::into_inner);
        for (col_idx, rc) in row.retained {
            let key =
                CellKey { query_id: query_id.to_owned(), result_index, row: row_idx, column: u32::try_from(col_idx).unwrap_or(u32::MAX) };
            cells.insert(key, rc);
        }
    }
    row.cells
}

/// Closes any open portal on the session using `Close('P', "") + Sync` (never `CancelRequest`).
/// Drops any held rows (returning their `CellBudget`) and updates `tx_state` from `ReadyForQuery`.
pub(super) async fn close_cursor(actor: &mut SessionActor, password: &[u8]) {
    let Some(mut cur) = actor.cursor.take() else { return };
    cur.held.clear();
    if actor.socket_dead || cur.reader.done {
        return;
    }
    if cur.reader.close_portal(&mut actor.stream, &mut actor.state, password).await.is_err() {
        actor.closing = true;
        actor.socket_dead = true;
    } else {
        actor.tx_state.update_status(actor.state.tx_status);
    }
}

/// Outcome of reading one page from an [`OpenCursor`].
pub(super) enum CursorPageOutcome {
    /// Page completed; `keep_cursor` says whether the cursor should remain open.
    Ready { keep_cursor: bool },
    /// Caller dropped inside a user transaction; cursor and held rows stay intact (Rule 6).
    PausedInTx,
}

/// Reads one page from `cur`, draining every `Execute(n)` batch to `PortalSuspended` or completion
/// so no unread rows remain on the socket (Rules 1, 3, 5, 6).
#[allow(clippy::too_many_arguments)]
pub(super) async fn read_cursor_page(
    actor: &mut SessionActor,
    cur: &mut OpenCursor,
    ctrl: &mut RunControl<'_>,
    caller_cancel: &CancellationToken,
    password: &[u8],
    page_rows: usize,
    res: &mut QueryResult,
    run_bytes: &mut usize,
    max_run_bytes: usize,
    over_budget: &mut bool,
    in_tx: bool,
) -> Result<CursorPageOutcome, (StatementError, bool)> {
    let max_single_page = MAX_RUN_RESPONSE_BYTES.saturating_sub(RESPONSE_FIXED_RESERVE);
    let policy = if in_tx { CancelPolicy::IgnoreCallerCancel } else { CancelPolicy::WireCancel };
    let target = CancelTarget::from_actor(actor);
    let mut page_buf: Vec<StreamedRow> = Vec::new();
    let mut page_bytes = 0usize;
    let mut oversized_stop = false;

    // 1. Serve previously held rows first.
    while page_buf.len() < page_rows {
        let Some(front) = cur.held.front() else { break };
        let est = front.est_bytes();
        let run_rem = max_run_bytes.saturating_sub(*run_bytes);
        let fits = if page_buf.is_empty() {
            est <= run_rem
        } else {
            page_bytes < MAX_PAGE_BYTES && page_bytes.saturating_add(est) <= MAX_PAGE_BYTES && est <= run_rem
        };
        if !fits {
            if page_buf.is_empty() {
                oversized_stop = true;
                *over_budget = true;
                res.cut = true;
            }
            break;
        }
        let Some(row) = cur.held.pop_front() else { break };
        page_bytes = page_bytes.saturating_add(est);
        *run_bytes = run_bytes.saturating_add(est);
        page_buf.push(row);
    }

    // 2. Pull batches from the portal until the page is filled (plus 1 lookahead) or exhausted.
    while !oversized_stop
        && page_buf.len() < page_rows
        && page_bytes < MAX_PAGE_BYTES
        && cur.held.is_empty()
        && !cur.reader.portal_exhausted
        && !cur.reader.done
    {
        if in_tx && caller_cancel.is_cancelled() {
            requeue_front(&mut cur.held, page_buf);
            return Ok(CursorPageOutcome::PausedInTx);
        }
        let need = (page_rows - page_buf.len()).saturating_add(1);
        let batch = need.min(safe_batch_rows(cur.reader.columns.len()));
        let batch_i32 = i32::try_from(batch).unwrap_or(CURSOR_BATCH_MAX_ROWS as i32);
        let batch_rows = fetch_one_batch(
            actor,
            &target,
            cur,
            ctrl,
            password,
            policy,
            batch_i32,
            page_buf.is_empty(),
            max_run_bytes.saturating_sub(*run_bytes),
            max_single_page,
        )
        .await?;

        let (rows, hit_oversized) = batch_rows;
        if in_tx && caller_cancel.is_cancelled() {
            requeue_front(&mut cur.held, rows);
            requeue_front(&mut cur.held, page_buf);
            return Ok(CursorPageOutcome::PausedInTx);
        }
        for row in rows {
            let est = row.est_bytes();
            let run_rem = max_run_bytes.saturating_sub(*run_bytes);
            let fits_page = page_buf.len() < page_rows
                && if page_buf.is_empty() {
                    est <= run_rem
                } else {
                    page_bytes < MAX_PAGE_BYTES && page_bytes.saturating_add(est) <= MAX_PAGE_BYTES && est <= run_rem
                };
            if fits_page {
                page_bytes = page_bytes.saturating_add(est);
                *run_bytes = run_bytes.saturating_add(est);
                page_buf.push(row);
            } else {
                cur.held.push_back(row);
            }
        }
        if hit_oversized {
            oversized_stop = true;
            *over_budget = true;
            res.cut = true;
            break;
        }
        if cur.reader.error.is_some() || ctrl.canceled || actor.closing {
            break;
        }
    }

    // 3. Exact has_more probe (only when no row is already held and portal is still open).
    if !oversized_stop
        && cur.held.is_empty()
        && !cur.reader.portal_exhausted
        && !cur.reader.done
        && cur.reader.error.is_none()
        && !ctrl.canceled
        && !actor.closing
    {
        if in_tx && caller_cancel.is_cancelled() {
            requeue_front(&mut cur.held, page_buf);
            return Ok(CursorPageOutcome::PausedInTx);
        }
        let (rows, hit_oversized) =
            fetch_one_batch(actor, &target, cur, ctrl, password, policy, 1, false, max_single_page, max_single_page).await?;
        if in_tx && caller_cancel.is_cancelled() {
            requeue_front(&mut cur.held, rows);
            requeue_front(&mut cur.held, page_buf);
            return Ok(CursorPageOutcome::PausedInTx);
        }
        if hit_oversized {
            oversized_stop = true;
            *over_budget = true;
            res.cut = true;
        } else {
            for row in rows {
                cur.held.push_back(row);
            }
        }
    }

    // 4. Hand out rows and register their retained cells.
    res.rows.reserve(page_buf.len());
    for row in page_buf {
        let row_idx = cur.next_row_index;
        cur.next_row_index = cur.next_row_index.saturating_add(1);
        let cells = store_row_cells(actor, &cur.query_id, cur.result_index, row_idx, row);
        res.rows.push(cells);
    }

    if let Some(err) = cur.reader.error.take() {
        res.error = Some(err);
    }
    res.has_more = !oversized_stop && res.error.is_none() && !ctrl.canceled && !actor.closing && !cur.held.is_empty();
    let keep_cursor = res.has_more;
    if !keep_cursor {
        cur.held.clear();
        if !actor.socket_dead && !cur.reader.done {
            let close_fut = cur.reader.close_portal(&mut actor.stream, &mut actor.state, password);
            match drive_io(
                &target,
                &mut actor.cmd_rx,
                &actor.lease,
                &mut actor.close_acks,
                &mut actor.closing,
                ctrl,
                close_fut,
                false,
                policy,
            )
            .await
            {
                DriveOutcome::Done(Ok(())) => {}
                DriveOutcome::Done(Err(_)) => return Err((cur.reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
                DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
            }
        }
        res.notices = std::mem::take(&mut cur.reader.notices);
    }
    actor.tx_state.update_status(actor.state.tx_status);
    Ok(CursorPageOutcome::Ready { keep_cursor })
}

fn requeue_front(held: &mut VecDeque<StreamedRow>, rows: Vec<StreamedRow>) {
    for row in rows.into_iter().rev() {
        held.push_front(row);
    }
}

#[allow(clippy::too_many_arguments)]
async fn fetch_one_batch(
    actor: &mut SessionActor,
    target: &CancelTarget,
    cur: &mut OpenCursor,
    ctrl: &mut RunControl<'_>,
    password: &[u8],
    policy: CancelPolicy,
    batch_size: i32,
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
    let mut hit_oversized = false;
    let cell_budget = Some(&actor.sessions.cell_budget);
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
            if hit_oversized { None } else { cell_budget },
        );
        match drive_io(target, &mut actor.cmd_rx, &actor.lease, &mut actor.close_acks, &mut actor.closing, ctrl, next_fut, false, policy)
            .await
        {
            DriveOutcome::Done(Ok(NextRow::Row(row))) => rows.push(row),
            DriveOutcome::Done(Ok(NextRow::Oversized)) => hit_oversized = true,
            DriveOutcome::Done(Ok(NextRow::Suspended | NextRow::End)) => break,
            DriveOutcome::Done(Err(_)) => return Err((cur.reader.error.take().unwrap_or_else(StatementError::unreachable), true)),
            DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
        }
    }
    Ok((rows, hit_oversized))
}
