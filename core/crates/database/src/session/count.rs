//! `CountRows`: exact `SELECT COUNT(*)` on a dedicated PostgreSQL connection inside
//! `BEGIN READ ONLY`, leaving the session's open cursor usable and unaffected by `CancelQuery`.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::{Code, Error};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::Sleep;
use tokio_util::sync::CancellationToken;

use crate::connect::RawConn;
use crate::model::Engine;
use crate::pg::query::{NextRow, PgRowReader, StatementError};
use crate::pg::value::{DbValue, DbValueKind};
use crate::pg::{self, PgSessionState};
use crate::pool::{DedicatedSpec, Lease};
use crate::service::Database;
use crate::session::browse::{check_browse_sql, err_untrusted, qualified_table, validate_filter, where_clause};
use crate::session::{session_unimplemented, CANCEL_STOP_WAIT};
use crate::transport::DbStream;

/// Maximum concurrent row counts per connection; the next is refused with `database.session_busy`.
pub const MAX_COUNTS_PER_CONNECTION: usize = 4;

/// Input to [`Database::count_rows`]. `Debug` omits `filter` and identifiers.
pub struct CountInput {
    pub session_id: String,
    pub workspace_id: String,
    pub schema: String,
    pub table: String,
    pub filter: String,
}

impl fmt::Debug for CountInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CountInput").field("session_id", &self.session_id).field("filter_len", &self.filter.len()).finish_non_exhaustive()
    }
}

/// Output of [`Database::count_rows`]; server refusals and cancels are carried in `error`.
#[derive(Clone, Debug)]
pub struct CountOutput {
    pub rows: i64,
    pub error: Option<StatementError>,
}

/// Tracks active row counts per connection.
#[derive(Default)]
pub(crate) struct Counts {
    per_conn: Mutex<HashMap<String, usize>>,
}

pub(crate) struct CountReservation {
    counts: Arc<Counts>,
    conn_id: String,
}

impl Drop for CountReservation {
    fn drop(&mut self) {
        let mut map = self.counts.per_conn.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(n) = map.get_mut(&self.conn_id) {
            if *n <= 1 {
                map.remove(&self.conn_id);
            } else {
                *n -= 1;
            }
        }
    }
}

impl Counts {
    pub(crate) fn reserve(self: &Arc<Self>, conn_id: &str) -> Result<CountReservation, Error> {
        let mut map = self.per_conn.lock().unwrap_or_else(PoisonError::into_inner);
        let active = map.get(conn_id).copied().unwrap_or(0);
        if active >= MAX_COUNTS_PER_CONNECTION {
            return Err(Error::new(Code::DatabaseSessionBusy, "too many row counts are running for this connection"));
        }
        map.insert(conn_id.to_owned(), active + 1);
        Ok(CountReservation { counts: Arc::clone(self), conn_id: conn_id.to_owned() })
    }
}

struct CountCancel {
    caller: CancellationToken,
    session: CancellationToken,
    spec: DedicatedSpec,
    has_key: bool,
    pid: i32,
    key: i32,
    canceled: bool,
    pending: Option<JoinHandle<bool>>,
    deadline: Option<Pin<Box<Sleep>>>,
}

impl CountCancel {
    fn new(caller: CancellationToken, session: CancellationToken, spec: DedicatedSpec, state: &PgSessionState) -> Self {
        Self {
            caller,
            session,
            spec,
            has_key: state.has_backend_key,
            pid: state.process_id,
            key: state.secret_key,
            canceled: false,
            pending: None,
            deadline: None,
        }
    }

    fn trigger(&mut self) {
        if self.canceled {
            return;
        }
        self.canceled = true;
        self.deadline = Some(Box::pin(tokio::time::sleep(CANCEL_STOP_WAIT)));
        if self.has_key {
            let (ssh, conn, tls_cfg) = (self.spec.ssh.clone(), self.spec.conn.clone(), self.spec.tls_cfg.clone());
            let (pid, key) = (self.pid, self.key);
            self.pending = Some(tokio::spawn(async move { pg::send_cancel_request(ssh.as_deref(), &conn, tls_cfg, pid, key).await }));
        }
    }

    async fn wait_pending(&mut self) {
        if let Some(handle) = self.pending.take() {
            let _ = handle.await;
        }
    }
}

enum DriveRes<T> {
    Done(T),
    TimedOut,
}

async fn drive_count_io<F, T>(cc: &mut CountCancel, lease: &Lease, fut: F) -> DriveRes<T>
where
    F: Future<Output = T>,
{
    let mut pinned = std::pin::pin!(fut);
    loop {
        tokio::select! {
            out = &mut pinned => return DriveRes::Done(out),
            () = cc.caller.cancelled(), if !cc.canceled => cc.trigger(),
            () = cc.session.cancelled(), if !cc.canceled => cc.trigger(),
            () = lease.cancelled(), if !cc.canceled => cc.trigger(),
            () = async {
                match &mut cc.deadline {
                    Some(sleep) => sleep.as_mut().await,
                    None => std::future::pending::<()>().await,
                }
            } => return DriveRes::TimedOut,
        }
    }
}

fn count_of(val: &DbValue) -> i64 {
    if val.kind == DbValueKind::Int {
        val.int_value
    } else {
        val.text.parse::<i64>().unwrap_or(0)
    }
}

fn canceled_output() -> CountOutput {
    CountOutput { rows: 0, error: Some(StatementError::canceled()) }
}

async fn run_count_stmt(
    stream: &mut DbStream,
    state: &mut PgSessionState,
    cc: &mut CountCancel,
    lease: &Lease,
    sql: &str,
    pw: &[u8],
    read_value: bool,
) -> (Result<CountOutput, ()>, bool) {
    let mut reader = match drive_count_io(cc, lease, PgRowReader::start(stream, state, sql, &[], pw)).await {
        DriveRes::Done(Ok(r)) => r,
        DriveRes::Done(Err((saved_err, _))) => {
            return (Ok(CountOutput { rows: 0, error: Some(saved_err.unwrap_or_else(StatementError::unreachable)) }), true);
        }
        DriveRes::TimedOut => return (Ok(canceled_output()), true),
    };

    let mut rows = 0i64;
    let mut bad_row = false;
    if read_value && !reader.done {
        match drive_count_io(cc, lease, reader.next_row(stream, state, pw, Some(crate::session::MAX_PAGE_BYTES), None)).await {
            DriveRes::Done(Ok(NextRow::Row(row))) => match row.cells.as_slice() {
                [val] => rows = count_of(val),
                _ => bad_row = true,
            },
            DriveRes::Done(Ok(NextRow::Oversized)) => bad_row = true,
            DriveRes::Done(Ok(NextRow::Suspended | NextRow::End)) => {}
            DriveRes::Done(Err(_)) => {
                return (Ok(CountOutput { rows: 0, error: Some(reader.error.take().unwrap_or_else(StatementError::unreachable)) }), true);
            }
            DriveRes::TimedOut => return (Ok(canceled_output()), true),
        }
    }

    if !reader.done {
        match drive_count_io(cc, lease, reader.drain_to_ready(stream, state, pw)).await {
            DriveRes::Done(Ok(())) => {}
            DriveRes::Done(Err(_)) => {
                return (Ok(CountOutput { rows: 0, error: Some(reader.error.take().unwrap_or_else(StatementError::unreachable)) }), true);
            }
            DriveRes::TimedOut => return (Ok(canceled_output()), true),
        }
    }

    let error = reader.error.take().or_else(|| bad_row.then(|| StatementError::query_failed("unexpected count result")));
    (Ok(CountOutput { rows, error }), false)
}

async fn execute_count(
    lease: Lease,
    caller_cancel: CancellationToken,
    session_cancel: CancellationToken,
    sql: String,
    _reservation: CountReservation,
) -> Result<CountOutput, Error> {
    let open_cancel = CancellationToken::new();
    let pool_handle = lease.handle();
    let (db_conn, spec) = tokio::select! {
        res = pool_handle.open_dedicated(&open_cancel) => res?,
        () = caller_cancel.cancelled() => {
            open_cancel.cancel();
            return Ok(canceled_output());
        }
        () = session_cancel.cancelled() => {
            open_cancel.cancel();
            return Ok(canceled_output());
        }
    };
    let (mut stream, mut state, _forward) = match db_conn.raw {
        RawConn::Postgres { stream, state } => (stream, state, db_conn.forward),
        RawConn::MySql { .. } => return Err(session_unimplemented("MySQL row counting is not yet implemented")),
    };
    if !state.is_trusted() {
        pg::terminate_conn(&mut stream).await;
        return Err(err_untrusted());
    }
    if sql.as_bytes().contains(&0) {
        pg::terminate_conn(&mut stream).await;
        return Ok(CountOutput { rows: 0, error: Some(StatementError::query_failed("statement contains a NUL byte")) });
    }
    if caller_cancel.is_cancelled() || session_cancel.is_cancelled() || lease.handle().is_cancelled() {
        pg::terminate_conn(&mut stream).await;
        return Ok(canceled_output());
    }

    let pw = lease.handle().password().unwrap_or_default();
    let mut cc = CountCancel::new(caller_cancel, session_cancel, spec, &state);
    let (begin_res, mut dead) = run_count_stmt(&mut stream, &mut state, &mut cc, &lease, "BEGIN READ ONLY", &pw, false).await;
    let out = match begin_res {
        Ok(CountOutput { error: None, .. }) if !cc.canceled && !dead => {
            let (cnt_res, cnt_dead) = run_count_stmt(&mut stream, &mut state, &mut cc, &lease, &sql, &pw, true).await;
            dead = cnt_dead;
            cnt_res.unwrap_or_else(|()| canceled_output())
        }
        Ok(CountOutput { error: None, .. }) => canceled_output(),
        Ok(err_out) => err_out,
        Err(()) => canceled_output(),
    };
    cc.wait_pending().await;
    if !dead {
        pg::terminate_conn(&mut stream).await;
    }
    Ok(out)
}

impl Database {
    /// Counts rows matching `filter` on a dedicated connection inside `BEGIN READ ONLY`.
    pub async fn count_rows(self: &Arc<Self>, input: CountInput) -> Result<CountOutput, Error> {
        let _epoch = self.require_unlocked()?;
        let (handle, conn) = self.resolve_session(&input.session_id, &input.workspace_id).await?;
        if conn.engine != Engine::Postgres {
            return Err(session_unimplemented("MySQL row counting is not yet implemented"));
        }
        let desc = self.describe_table(&handle.conn_id, &input.workspace_id, &handle.database, &input.schema, &input.table).await?;
        let filter = validate_filter(&input.filter)?;
        let sql = format!("SELECT COUNT(*) FROM {}{}", qualified_table(&desc), where_clause(&filter));
        check_browse_sql(&sql)?;

        let reservation = self.counts.reserve(&handle.conn_id)?;
        let lease = self.acquire(&handle.conn_id, &input.workspace_id).await?;
        let caller_cancel = CancellationToken::new();
        let _drop_guard = caller_cancel.clone().drop_guard();
        let session_cancel = handle.session_cancel.clone();
        let (reply_tx, reply_rx) = oneshot::channel();
        self.sessions.tasks.spawn(async move {
            let res = execute_count(lease, caller_cancel, session_cancel, sql, reservation).await;
            let _ = reply_tx.send(res);
        });
        reply_rx.await.map_err(|_| Error::new(Code::Unavailable, "the count was closed"))?
    }
}
