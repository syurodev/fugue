//! Execution of one agent read statement on a brand-new dedicated PostgreSQL connection.
//!
//! Enforces concurrency limit (8), connection trust, role check (layer 4b), `BEGIN READ ONLY` +
//! `SET LOCAL statement_timeout` (layer 4), plan check, extended-protocol portal caps (layer 5),
//! rollback/cancel + terminate, and history recording with `by_agent = true` under one deadline
//! and cancel select.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::policy::{refuse, AgentLimits, AGENT_CLOSE_TIMEOUT, REFUSE_CONN_CHANGED, REFUSE_LOCKED_OR_ENDED, REFUSE_UNTRUSTED};
use super::read::{exec_simple_drain, read_portal_result, ReadCtx};
use super::redact::AgentTextMask;
use super::role::check_pg_role;
use super::AgentResult;
use crate::connect::RawConn;
use crate::history::Run;
use crate::model::Connection;
use crate::pg::{self, PgSessionState};
use crate::pool::DedicatedSpec;
use crate::service::Database;
use crate::transport::DbStream;

pub(crate) struct AgentExecReq<'a> {
    pub(crate) conn: &'a Connection,
    pub(crate) workspace_id: &'a str,
    pub(crate) session_id: &'a str,
    pub(crate) sql: &'a str,
    pub(crate) explain: bool,
    pub(crate) is_show: bool,
    pub(crate) limits: AgentLimits,
    pub(crate) mask: Option<AgentTextMask>,
    pub(crate) cancel: CancellationToken,
}

pub(super) fn refuse_if_cancelled(
    lease_cancelled: bool,
    epoch_cancel: &CancellationToken,
    caller_cancel: &CancellationToken,
) -> Result<(), Error> {
    if epoch_cancel.is_cancelled() || caller_cancel.is_cancelled() {
        return Err(refuse(REFUSE_LOCKED_OR_ENDED));
    }
    if lease_cancelled {
        return Err(refuse(REFUSE_CONN_CHANGED));
    }
    Ok(())
}

fn conn_record_matches(used: &Connection, current: &Connection) -> bool {
    used.id == current.id
        && used.updated_at == current.updated_at
        && used.engine == current.engine
        && used.port == current.port
        && used.auth == current.auth
        && used.ssl_mode == current.ssl_mode
        && used.scope == current.scope
        && used.settings == current.settings
}

pub(super) async fn ensure_conn_unchanged(
    db: &Database,
    used: &Connection,
    workspace_id: &str,
    epoch_cancel: &CancellationToken,
    caller_cancel: &CancellationToken,
) -> Result<(), Error> {
    if epoch_cancel.is_cancelled() || caller_cancel.is_cancelled() {
        return Err(refuse(REFUSE_LOCKED_OR_ENDED));
    }
    let current = match db.get(&used.id, workspace_id).await {
        Ok(c) => c,
        Err(_) if epoch_cancel.is_cancelled() || caller_cancel.is_cancelled() => {
            return Err(refuse(REFUSE_LOCKED_OR_ENDED));
        }
        Err(_) => return Err(refuse(REFUSE_CONN_CHANGED)),
    };
    if epoch_cancel.is_cancelled() || caller_cancel.is_cancelled() {
        return Err(refuse(REFUSE_LOCKED_OR_ENDED));
    }
    if !conn_record_matches(used, &current) {
        return Err(refuse(REFUSE_CONN_CHANGED));
    }
    Ok(())
}

struct ActiveBackend {
    spec: DedicatedSpec,
    pid: i32,
    secret: i32,
    has_key: bool,
}

pub(super) async fn finish_conn(mut stream: DbStream, tx_open: bool, forward: Option<crate::ports::TunnelForward>) {
    if tx_open {
        let mut st = PgSessionState::default();
        let _ = tokio::time::timeout(AGENT_CLOSE_TIMEOUT, exec_simple_drain(&mut stream, &mut st, "ROLLBACK")).await;
    }
    let _ = tokio::time::timeout(AGENT_CLOSE_TIMEOUT, pg::terminate_conn(&mut stream)).await;
    drop(stream);
    drop(forward);
}

async fn send_cancel(active: &Mutex<Option<ActiveBackend>>) {
    let maybe = active.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(b) = maybe {
        if b.has_key {
            let _ = tokio::time::timeout(
                AGENT_CLOSE_TIMEOUT,
                pg::send_cancel_request(b.spec.ssh.as_deref(), &b.spec.conn, b.spec.tls_cfg, b.pid, b.secret),
            )
            .await;
        }
    }
}

struct SessionOutcome {
    conn: Connection,
    result: AgentResult,
    role_note: Option<String>,
    stream: DbStream,
    tx_open: bool,
    forward: Option<crate::ports::TunnelForward>,
    capped: bool,
    lease_cancelled: bool,
}

async fn run_on_lease(
    lease: &crate::pool::Lease,
    req: &AgentExecReq<'_>,
    active: &Mutex<Option<ActiveBackend>>,
    stmt_sent: &AtomicBool,
) -> Result<SessionOutcome, Error> {
    // Always take env_label and sensitive_columns from the record the lease opened with.
    let conn = lease.handle().conn().clone();
    let (db_conn, spec) = lease.handle().open_dedicated(&req.cancel).await?;
    let (mut stream, mut state, forward) = match db_conn.raw {
        RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
        RawConn::MySql { .. } => return Err(refuse("MySQL is not supported yet for agent database tools")),
    };
    *active.lock().unwrap_or_else(PoisonError::into_inner) =
        Some(ActiveBackend { spec, pid: state.process_id, secret: state.secret_key, has_key: state.has_backend_key });
    if !state.is_trusted() {
        finish_conn(stream, false, forward).await;
        return Err(refuse(REFUSE_UNTRUSTED));
    }
    let role_note = match check_pg_role(&mut stream, &mut state, &conn.settings.env_label).await {
        Ok(note) => note,
        Err(err) => {
            finish_conn(stream, state.tx_status != b'I', forward).await;
            return Err(err);
        }
    };
    let ms = req.limits.timeout.as_millis();
    let begin_sql = format!("BEGIN READ ONLY; SET LOCAL statement_timeout = '{ms}ms'");
    if exec_simple_drain(&mut stream, &mut state, &begin_sql).await.is_err() {
        finish_conn(stream, state.tx_status != b'I', forward).await;
        return Err(Error::new(Code::DatabaseUnreachable, "could not prepare the agent database transaction"));
    }
    let password = lease.handle().password().unwrap_or_default();
    let rctx = ReadCtx {
        conn: &conn,
        lease,
        password: &password,
        explain: req.explain,
        is_show: req.is_show,
        limits: req.limits,
        mask: req.mask.as_ref(),
    };
    let outcome = read_portal_result(&mut stream, &mut state, req.sql, &rctx, stmt_sent).await;
    Ok(SessionOutcome {
        conn,
        result: outcome.result,
        role_note,
        stream,
        tx_open: state.tx_status != b'I',
        forward,
        capped: outcome.capped,
        lease_cancelled: lease.handle().is_cancelled(),
    })
}

async fn run_agent_session(
    db: &Arc<Database>,
    req: &AgentExecReq<'_>,
    active: &Mutex<Option<ActiveBackend>>,
    stmt_sent: &AtomicBool,
) -> Result<SessionOutcome, Error> {
    let lease = db.acquire(&req.conn.id, req.workspace_id).await?;
    tokio::select! {
        res = run_on_lease(&lease, req, active, stmt_sent) => res,
        () = lease.cancelled() => Err(refuse(REFUSE_CONN_CHANGED)),
    }
}

/// Runs one agent PostgreSQL statement on a fresh dedicated connection, closing it afterward.
pub(crate) async fn exec_agent_pg(db: &Arc<Database>, req: AgentExecReq<'_>) -> Result<AgentResult, Error> {
    let _permit = Arc::clone(&db.agent_slots)
        .try_acquire_owned()
        .map_err(|_| Error::new(Code::Unavailable, "too many agent database statements are running; try again shortly"))?;
    let epoch_cancel = db.pools.epoch_cancel();
    let deadline = Instant::now() + req.limits.timeout.saturating_add(req.limits.host_grace);
    let started_at = db.parts.clock.now();
    let active: Mutex<Option<ActiveBackend>> = Mutex::new(None);
    let stmt_sent = AtomicBool::new(false);

    let wait_res = tokio::select! {
        res = tokio::time::timeout_at(deadline, run_agent_session(db, &req, &active, &stmt_sent)) => match res {
            Ok(inner) => inner,
            Err(_) => Err(Error::new(Code::DatabaseTimeout, "the statement timed out")),
        },
        () = epoch_cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
        () = req.cancel.cancelled() => Err(refuse(REFUSE_LOCKED_OR_ENDED)),
    };

    let duration = db.parts.clock.now().duration_since(started_at).unwrap_or(Duration::ZERO);
    let was_sent = stmt_sent.load(Ordering::Acquire);
    match wait_res {
        Ok(mut out) => {
            if out.capped {
                drop(out.stream);
                drop(out.forward);
                send_cancel(&active).await;
            } else {
                *active.lock().unwrap_or_else(PoisonError::into_inner) = None;
                finish_conn(out.stream, out.tx_open, out.forward).await;
            }
            if was_sent {
                let err_code = out.result.error.as_ref().map(|e| e.code.as_str()).unwrap_or("");
                let rows = if out.result.has_rows_affected {
                    out.result.rows_affected
                } else {
                    i64::try_from(out.result.rows.len()).unwrap_or(i64::MAX)
                };
                db.record(
                    &out.conn,
                    Run { sql: req.sql, started_at, duration, rows, error_code: err_code, by_agent: true, session_id: req.session_id },
                )
                .await;
            }
            refuse_if_cancelled(out.lease_cancelled, &epoch_cancel, &req.cancel)?;
            ensure_conn_unchanged(db, &out.conn, req.workspace_id, &epoch_cancel, &req.cancel).await?;
            out.result.role_note = out.role_note;
            Ok(out.result)
        }
        Err(err) => {
            send_cancel(&active).await;
            if was_sent {
                db.record(
                    req.conn,
                    Run {
                        sql: req.sql,
                        started_at,
                        duration,
                        rows: 0,
                        error_code: err.code().as_str(),
                        by_agent: true,
                        session_id: req.session_id,
                    },
                )
                .await;
            }
            if err.message() == REFUSE_CONN_CHANGED && (epoch_cancel.is_cancelled() || req.cancel.is_cancelled()) {
                return Err(refuse(REFUSE_LOCKED_OR_ENDED));
            }
            Err(err)
        }
    }
}
