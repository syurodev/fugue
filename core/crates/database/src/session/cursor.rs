//! Portal cursor lifecycle and `FetchPage` reading inside the owning `SessionActor` task
//! (FUG-672 part 3b, Rules 1–7, PR #780 items 1–9).

use std::collections::VecDeque;
use std::sync::PoisonError;
use std::time::SystemTime;

use fugue_sqlclassify::Kind;
use tokio_util::sync::CancellationToken;

use crate::pg::query::{PgRowReader, StatementError};
use crate::pg::stream::StreamedRow;
use crate::session::actor::SessionActor;
use crate::session::control::{drive_io, CancelPolicy, CancelTarget, DriveOutcome, RunControl};
use crate::session::cursor_batch::{adaptive_batch_rows, fetch_one_batch};
use crate::session::types::{QueryResult, CURSOR_BATCH_MAX_ROWS, CURSOR_CLOSE_TIMEOUT, MAX_PAGE_BYTES, MAX_RUN_RESPONSE_BYTES};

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
    pub(super) seen_rows: u64,
    pub(super) seen_bytes: u64,
    pub(super) last_batch: usize,
    /// A row too large to keep was discarded after the held rows; the result ends there.
    pub(super) dropped_row: bool,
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

/// Outcome of reading one page from an [`OpenCursor`].
pub(super) enum CursorPageOutcome {
    /// Page completed; `keep_cursor` says whether the cursor should remain open.
    Ready { keep_cursor: bool },
    /// Caller dropped inside a user transaction; cursor and held rows stay intact (Rule 6).
    PausedInTx,
}

/// Reads one page from `cur`, draining every `Execute(n)` batch to `PortalSuspended` or completion
/// so no unread rows remain on the socket (Rules 1, 3, 5, 6, PR #780 items 1–9).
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

    // A caller that left before the page began consumes no held row (Rule 6).
    if in_tx && caller_cancel.is_cancelled() {
        ctrl.poll_between_statements(actor, policy);
        if departed(actor, ctrl, caller_cancel, in_tx) {
            return Ok(CursorPageOutcome::PausedInTx);
        }
    }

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
        && !cur.dropped_row
        && page_buf.len() < page_rows
        && page_bytes < MAX_PAGE_BYTES
        && cur.held.is_empty()
        && !cur.reader.portal_exhausted
        && !cur.reader.done
    {
        ctrl.poll_between_statements(actor, policy);
        if ctrl.canceled || actor.closing {
            break;
        }
        if departed(actor, ctrl, caller_cancel, in_tx) {
            requeue_front(&mut cur.held, page_buf);
            return Ok(CursorPageOutcome::PausedInTx);
        }
        let need = (page_rows - page_buf.len()).saturating_add(1);
        let rem_bytes = MAX_PAGE_BYTES.saturating_sub(page_bytes).min(max_run_bytes.saturating_sub(*run_bytes));
        let batch = adaptive_batch_rows(cur, need, rem_bytes);
        cur.last_batch = batch;
        let batch_i32 = i32::try_from(batch).unwrap_or(CURSOR_BATCH_MAX_ROWS as i32);
        let next_row_base = cur.next_row_index.saturating_add(page_buf.len() as u64);
        let batch_rows = fetch_one_batch(
            actor,
            &target,
            cur,
            ctrl,
            password,
            policy,
            batch_i32,
            next_row_base,
            page_buf.is_empty(),
            max_run_bytes.saturating_sub(*run_bytes),
            max_single_page,
        )
        .await;
        let (rows, hit_oversized) = match batch_rows {
            Ok(v) => v,
            Err(e) => {
                actor.cells.lock().unwrap_or_else(PoisonError::into_inner).clear_staging();
                return Err(e);
            }
        };
        // Recorded before any pause, so a later FetchPage still ends at the dropped row.
        cur.dropped_row |= hit_oversized;
        if departed(actor, ctrl, caller_cancel, in_tx) {
            requeue_front(&mut cur.held, rows);
            requeue_front(&mut cur.held, page_buf);
            return Ok(CursorPageOutcome::PausedInTx);
        }
        let mut page_full = false;
        for row in rows {
            let est = row.est_bytes();
            cur.seen_rows = cur.seen_rows.saturating_add(1);
            cur.seen_bytes = cur.seen_bytes.saturating_add(est as u64);
            if !page_full {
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
                    continue;
                }
                page_full = true;
            }
            cur.held.push_back(row);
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
        && !cur.dropped_row
        && cur.held.is_empty()
        && !cur.reader.portal_exhausted
        && !cur.reader.done
        && cur.reader.error.is_none()
        && !ctrl.canceled
        && !actor.closing
    {
        ctrl.poll_between_statements(actor, policy);
        if !ctrl.canceled && !actor.closing {
            if departed(actor, ctrl, caller_cancel, in_tx) {
                requeue_front(&mut cur.held, page_buf);
                return Ok(CursorPageOutcome::PausedInTx);
            }
            let next_row_base = cur.next_row_index.saturating_add(page_buf.len() as u64);
            let probe =
                fetch_one_batch(actor, &target, cur, ctrl, password, policy, 1, next_row_base, false, max_single_page, max_single_page)
                    .await;
            let (rows, hit_oversized) = match probe {
                Ok(v) => v,
                Err(e) => {
                    actor.cells.lock().unwrap_or_else(PoisonError::into_inner).clear_staging();
                    return Err(e);
                }
            };
            cur.dropped_row |= hit_oversized;
            if departed(actor, ctrl, caller_cancel, in_tx) {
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
    }

    // 4. Hand out rows and publish their staged cells.
    if cur.dropped_row && cur.held.is_empty() {
        oversized_stop = true;
        *over_budget = true;
        res.cut = true;
    }
    res.rows.reserve(page_buf.len());
    for row in page_buf {
        cur.next_row_index = cur.next_row_index.saturating_add(1);
        res.rows.push(row.cells);
    }
    let more_may_remain = !cur.held.is_empty() || !cur.reader.portal_exhausted;
    res.has_more = !oversized_stop && cur.reader.error.is_none() && !ctrl.canceled && !actor.closing && !cur.held.is_empty();
    let keep_cursor = res.has_more;
    {
        let mut cells = actor.cells.lock().unwrap_or_else(PoisonError::into_inner);
        cells.commit_staging_before(&cur.query_id, cur.result_index, cur.next_row_index);
        if !keep_cursor {
            cells.clear_staging();
        }
    }
    if !keep_cursor {
        cur.held.clear();
        if !actor.socket_dead && !cur.reader.done {
            let close_fut = cur.reader.close_portal(&mut actor.stream, &mut actor.state, password);
            let bounded = tokio::time::timeout(CURSOR_CLOSE_TIMEOUT, close_fut);
            match drive_io(
                &target,
                &mut actor.cmd_rx,
                &actor.lease,
                &mut actor.close_acks,
                &mut actor.closing,
                ctrl,
                bounded,
                false,
                policy,
            )
            .await
            {
                DriveOutcome::Done(Ok(Ok(()))) => {}
                DriveOutcome::Done(Ok(Err(_)) | Err(_)) => {
                    return Err((cur.reader.error.take().unwrap_or_else(StatementError::unreachable), true));
                }
                DriveOutcome::CanceledBeforeStart | DriveOutcome::TimedOut => return Err((StatementError::canceled(), true)),
            }
        }
    }
    // Item 1: inspect reader.error AFTER close_portal so implicit-commit errors are never swallowed.
    if let Some(err) = cur.reader.error.take() {
        res.error = Some(err);
    }
    // Item 2: if canceled or closing while rows may still remain, surface canceled instead of partial completion.
    if res.error.is_none() && (ctrl.canceled || actor.closing) && more_may_remain {
        res.error = Some(StatementError::canceled());
    }
    if res.error.is_some() {
        res.has_more = false;
    }
    // Item 9: return notices collected so far on every page, counted against the response budget.
    for notice in std::mem::take(&mut cur.reader.notices) {
        let nb = notice.len().saturating_add(16);
        if *over_budget || run_bytes.saturating_add(nb) > max_run_bytes {
            *over_budget = true;
            res.cut = true;
            break;
        }
        *run_bytes = run_bytes.saturating_add(nb);
        res.notices.push(notice);
    }
    actor.tx_state.update_status(actor.state.tx_status);
    Ok(CursorPageOutcome::Ready { keep_cursor })
}

/// Whether a page inside a user transaction must pause because its caller left. A real
/// `CancelQuery` or close still cancels (Rule 6).
fn departed(actor: &SessionActor, ctrl: &RunControl<'_>, caller_cancel: &CancellationToken, in_tx: bool) -> bool {
    in_tx && caller_cancel.is_cancelled() && !ctrl.canceled && !actor.closing
}

fn requeue_front(held: &mut VecDeque<StreamedRow>, rows: Vec<StreamedRow>) {
    for row in rows.into_iter().rev() {
        held.push_front(row);
    }
}
