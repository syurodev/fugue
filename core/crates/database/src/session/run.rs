//! Execution of one `RunQuery` run inside the owning `SessionActor` task.
//!
//! Enforces prod warning checks (initial + per-statement, Rule 7), cancel propagation across
//! statements and caller drop (Rules 4 & 5), cursor eligibility (Rules 1 & 2), and history.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::Error;
use fugue_sqlclassify::{split, Dialect, Kind, Statement};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::history::Run;
use crate::model::Connection;
use crate::pg::query::StatementError;
use crate::pg::PgSessionState;
use crate::service::Database;
use crate::session::actor::SessionActor;
use crate::session::control::{CancelPolicy, RunControl};
use crate::session::cursor::RESPONSE_FIXED_RESERVE;
use crate::session::cursor_batch::clamp_page_rows;
use crate::session::owner::CommitGuard;
use crate::session::run_stmt::{exec_portal, start_and_read};
use crate::session::{warning_required, QueryResult, RunExtra, RunOutput, MAX_RUN_RESPONSE_BYTES};

const WARNING_ORDER: [&str; 5] = ["write", "ddl", "unknown", "no_where", "untrusted"];

pub(super) struct ActiveRun {
    pub(super) conn: Connection,
    pub(super) page_rows: usize,
    pub(super) acknowledged_warning: bool,
    pub(super) sql: String,
    pub(super) extra: RunExtra,
    /// A `CancelQuery` arrived while the run waited for the old cursor to close.
    pub(super) canceled: bool,
    pub(super) caller_cancel: CancellationToken,
    pub(super) reply: oneshot::Sender<Result<RunOutput, Error>>,
}

fn warning_reasons(stmts: &[Statement<'_>], untrusted: bool) -> Vec<String> {
    let mut flags = [false; 5];
    for st in stmts {
        if !st.mutating() {
            continue;
        }
        match st.kind {
            Kind::Write => flags[0] = true,
            Kind::Ddl => flags[1] = true,
            Kind::Unknown => flags[2] = true,
            Kind::Read => {}
        }
        if st.no_where {
            flags[3] = true;
        }
    }
    flags[4] = untrusted;
    WARNING_ORDER.iter().zip(flags).filter(|&(_, on)| on).map(|(name, _)| (*name).to_owned()).collect()
}

fn new_result(index: u32, st: &Statement<'_>) -> QueryResult {
    QueryResult {
        index,
        kind: st.kind,
        start_offset: u32::try_from(st.start).unwrap_or(u32::MAX),
        end_offset: u32::try_from(st.end).unwrap_or(u32::MAX),
        warnings: if st.no_where { vec!["no_where".to_owned()] } else { Vec::new() },
        columns: Vec::new(),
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

fn check_initial_warning(conn: &Connection, acknowledged: bool, stmts: &mut [Statement<'_>], state: &PgSessionState) -> Result<(), Error> {
    let untrusted = !state.is_trusted();
    if untrusted {
        for st in stmts.iter_mut() {
            st.distrust();
        }
    }
    let needs_ack = conn.prod_like() && conn.settings.warn_before_prod_writes && !acknowledged;
    if needs_ack && stmts.iter().any(Statement::mutating) {
        return Err(warning_required(warning_reasons(stmts, untrusted)));
    }
    Ok(())
}

pub(super) async fn run_statements(actor: &mut SessionActor, db: &Arc<Database>, active: ActiveRun) {
    let mut stmts = split(&active.sql, Dialect::Postgres);
    let query_id = match db.new_id("create a query id") {
        Ok(id) => id,
        Err(err) => {
            let _ = active.reply.send(Err(err));
            return;
        }
    };
    if active.extra.require_trusted && !actor.state.is_trusted() {
        let _ = active.reply.send(Err(crate::session::browse::err_untrusted()));
        return;
    }
    if let Err(err) = check_initial_warning(&active.conn, active.acknowledged_warning, &mut stmts, &actor.state) {
        let _ = active.reply.send(Err(err));
        return;
    }

    let password = actor.lease.handle().password().unwrap_or_default();
    let needs_ack = active.conn.prod_like() && active.conn.settings.warn_before_prod_writes && !active.acknowledged_warning;
    let page_rows = clamp_page_rows(active.page_rows);
    let max_run_bytes = MAX_RUN_RESPONSE_BYTES.saturating_sub(RESPONSE_FIXED_RESERVE);
    let mut run_bytes = 0usize;
    let mut over_budget = false;
    let mut results = Vec::with_capacity(stmts.len().min(16));
    let mut ctrl = RunControl::new(&active.caller_cancel);
    ctrl.canceled = active.canceled;

    for idx in 0..stmts.len() {
        ctrl.poll_between_statements(actor, CancelPolicy::WireCancel);
        let index = u32::try_from(idx).unwrap_or(u32::MAX);
        if ctrl.canceled {
            let mut res = new_result(index, &stmts[idx]);
            res.error = Some(StatementError::canceled());
            results.push(res);
            break;
        }
        // Rule 7: re-check trust before every statement in the run.
        if !actor.state.is_trusted() {
            let was = stmts[idx].mutating();
            stmts[idx].distrust();
            if needs_ack && !was && stmts[idx].mutating() {
                let mut res = new_result(index, &stmts[idx]);
                res.error = Some(StatementError::warning_required());
                results.push(res);
                break;
            }
        }
        let started_at = actor.clock.now();
        let is_last = idx + 1 == stmts.len();
        let (res, stop) = exec_one(
            actor,
            db,
            &mut ctrl,
            &active.caller_cancel,
            &active.conn,
            &query_id,
            &stmts[idx],
            &active.extra,
            index,
            is_last,
            &password,
            page_rows,
            &mut run_bytes,
            max_run_bytes,
            &mut over_budget,
            started_at,
        )
        .await;
        let succeeded = res.error.is_none();
        results.push(res);
        if stop {
            if succeeded && (ctrl.canceled || actor.closing) {
                if let Some(next_st) = stmts.get(idx + 1) {
                    let mut next_res = new_result(u32::try_from(idx + 1).unwrap_or(u32::MAX), next_st);
                    next_res.error = Some(StatementError::canceled());
                    results.push(next_res);
                }
            }
            break;
        }
        #[cfg(test)]
        if let Some(hook) = actor.sessions.take_between_stmt_hook() {
            hook();
            tokio::task::yield_now().await;
        }
    }

    if !ctrl.await_pending_cancel().await {
        actor.closing = true;
    }
    let _ = active.reply.send(Ok(RunOutput { query_id, results }));
}

#[allow(clippy::too_many_arguments)]
async fn exec_one(
    actor: &mut SessionActor,
    db: &Arc<Database>,
    ctrl: &mut RunControl<'_>,
    caller_cancel: &CancellationToken,
    conn: &Connection,
    query_id: &str,
    st: &Statement<'_>,
    extra: &RunExtra,
    index: u32,
    is_last: bool,
    password: &[u8],
    page_rows: usize,
    run_bytes: &mut usize,
    max_run_bytes: usize,
    over_budget: &mut bool,
    started_at: SystemTime,
) -> (QueryResult, bool) {
    let mut res = new_result(index, st);
    let history_sql = extra.history_sql.as_deref();
    if st.text.as_bytes().contains(&0) {
        res.error = Some(StatementError::query_failed("statement contains a NUL byte"));
        finish_record(actor, db, conn, st, history_sql, &mut res, started_at).await;
        return (res, true);
    }

    // Rules 1 & 2: only the LAST statement, classified Read and not mutating (after distrust),
    // keeps a portal cursor. Every other statement runs to ReadyForQuery before replying.
    let use_portal = is_last && st.kind == Kind::Read && !st.mutating() && !*over_budget;
    if use_portal {
        let stop = exec_portal(
            actor,
            ctrl,
            caller_cancel,
            query_id,
            st,
            &extra.params,
            index,
            password,
            page_rows,
            &mut res,
            run_bytes,
            max_run_bytes,
            over_budget,
        )
        .await;
        finish_record(actor, db, conn, st, history_sql, &mut res, started_at).await;
        return (res, stop);
    }

    let is_commit = is_commit_stmt(st, actor.state.is_trusted());
    let _commit = is_commit.then(|| CommitGuard::enter(&actor.sessions, &actor.session_id));
    let policy = if is_commit { CancelPolicy::IgnoreCallerCancel } else { CancelPolicy::WireCancel };
    let mut reader = match start_and_read(
        actor,
        ctrl,
        query_id,
        index,
        st.text,
        &extra.params,
        password,
        page_rows,
        &mut res,
        run_bytes,
        max_run_bytes,
        over_budget,
        policy,
    )
    .await
    {
        Ok(r) => r,
        Err((err, dead)) => {
            res.error = Some(err);
            if dead {
                actor.closing = true;
                actor.socket_dead = true;
            }
            finish_record(actor, db, conn, st, history_sql, &mut res, started_at).await;
            return (res, true);
        }
    };

    res.rows_affected = reader.rows_affected;
    res.has_rows_affected = reader.has_rows_affected;
    let notices = std::mem::take(&mut reader.notices);
    let notice_bytes: usize = notices.iter().map(|n| n.len() + 8).sum();
    if !notices.is_empty() && !*over_budget && run_bytes.saturating_add(notice_bytes) <= max_run_bytes {
        *run_bytes = run_bytes.saturating_add(notice_bytes);
        res.notices = notices;
    } else if !notices.is_empty() {
        *over_budget = true;
        res.cut = true;
    }
    if res.error.is_none() {
        res.error = reader.error.take();
    }
    let failed = res.error.is_some();
    finish_record(actor, db, conn, st, history_sql, &mut res, started_at).await;
    (res, failed || ctrl.canceled || actor.closing)
}

fn is_commit_stmt(st: &Statement<'_>, trusted: bool) -> bool {
    trusted && matches!(st.verb.as_str(), "COMMIT" | "END")
}

fn ends_chained_tx(st: &Statement<'_>) -> bool {
    if !matches!(st.verb.as_str(), "COMMIT" | "ROLLBACK" | "END" | "ABORT") {
        return false;
    }
    let mut prev = "";
    for word in st.text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        if word.is_empty() {
            continue;
        }
        if word.eq_ignore_ascii_case("CHAIN") && !prev.eq_ignore_ascii_case("NO") {
            return true;
        }
        prev = word;
    }
    false
}

async fn finish_record(
    actor: &mut SessionActor,
    db: &Arc<Database>,
    conn: &Connection,
    st: &Statement<'_>,
    history_sql: Option<&str>,
    res: &mut QueryResult,
    started_at: SystemTime,
) {
    let duration = actor.clock.now().duration_since(started_at).unwrap_or(Duration::ZERO);
    res.duration_ms = i64::try_from(duration.as_millis()).unwrap_or(i64::MAX);
    let rows = if res.has_rows_affected { res.rows_affected } else { i64::try_from(res.rows.len()).unwrap_or(i64::MAX) };
    let error_code = res.error.as_ref().map(|e| e.error_code.as_str()).unwrap_or("");
    let entry = Run { sql: history_sql.unwrap_or(st.text), started_at, duration, rows, error_code, by_agent: false, session_id: "" };
    db.record(conn, entry).await;
    if st.kind == Kind::Ddl || (st.kind == Kind::Unknown && st.mutating()) {
        db.invalidate_catalog(&conn.id);
        if actor.state.tx_status != b'I' {
            actor.ddl_in_tx = true;
        }
    }
    if actor.ddl_in_tx && ends_chained_tx(st) {
        db.invalidate_catalog(&conn.id);
        if res.error.is_none() {
            actor.ddl_in_tx = false;
        }
    }
    actor.finish_ddl_tx();
}
