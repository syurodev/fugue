//! Parameterized extended-protocol PostgreSQL runner for hardened catalog reads.
//!
//! Every catalog read runs inside `BEGIN READ ONLY` with `SET LOCAL search_path = pg_catalog`,
//! `lock_timeout = '5s'`, and `statement_timeout = '30s'`. All caller/server values travel as
//! extended-protocol bound parameters, never SQL string interpolation.

use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use postgres_protocol::IsNull;
use tokio_util::bytes::BytesMut;

use crate::pg::wire::parse_error_fields;
use crate::pg::{read_msg, write_buf, PgSessionState};
use crate::testconn::TestStep;
use crate::transport::DbStream;

const BEGIN_READ_ONLY_SQL: &str =
    "BEGIN READ ONLY; SET LOCAL search_path = pg_catalog; SET LOCAL lock_timeout = '5s'; SET LOCAL statement_timeout = '30s'";
const ROLLBACK_SAVEPOINT_SQL: &str = "ROLLBACK TO SAVEPOINT fugue_cat; RELEASE SAVEPOINT fugue_cat";

const SQLSTATE_PERMISSION_DENIED: &str = "42501";
const SQLSTATE_LOCK_NOT_AVAILABLE: &str = "55P03";
const SQLSTATE_QUERY_CANCELED: &str = "57014";

/// One catalog query row: column values as raw bytes (`None` for SQL NULL).
pub(crate) type RawRow = Vec<Option<Vec<u8>>>;

/// Result of a byte-bounded catalog read. When `byte_truncated` is `true`, retention stopped at
/// the byte limit while the stream continued draining to `ReadyForQuery`.
pub(crate) struct BoundedRows {
    pub(crate) rows: Vec<RawRow>,
    pub(crate) byte_truncated: bool,
}

/// Typed catalog failure; never carries server text, host, user, DSN, or password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PgCatalogErr {
    PermissionDenied,
    Timeout,
    Unreachable,
}

fn classify_sqlstate(sqlstate: &str) -> PgCatalogErr {
    match sqlstate {
        SQLSTATE_PERMISSION_DENIED => PgCatalogErr::PermissionDenied,
        SQLSTATE_LOCK_NOT_AVAILABLE | SQLSTATE_QUERY_CANCELED => PgCatalogErr::Timeout,
        _ => PgCatalogErr::Unreachable,
    }
}

/// Parses all columns of a PostgreSQL `DataRow` message body into raw bytes (`None` for NULL).
pub(crate) fn parse_data_row(body: &[u8]) -> Result<RawRow, PgCatalogErr> {
    if body.len() < 2 {
        return Err(PgCatalogErr::Unreachable);
    }
    let count = i16::from_be_bytes([body[0], body[1]]);
    if count < 0 {
        return Err(PgCatalogErr::Unreachable);
    }
    let count = usize::try_from(count).map_err(|_| PgCatalogErr::Unreachable)?;
    let mut rest = &body[2..];
    let mut row = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        if rest.len() < 4 {
            return Err(PgCatalogErr::Unreachable);
        }
        let len = i32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
        rest = &rest[4..];
        if len < 0 {
            row.push(None);
            continue;
        }
        let len = usize::try_from(len).map_err(|_| PgCatalogErr::Unreachable)?;
        if rest.len() < len {
            return Err(PgCatalogErr::Unreachable);
        }
        row.push(Some(rest[..len].to_vec()));
        rest = &rest[len..];
    }
    if !rest.is_empty() {
        return Err(PgCatalogErr::Unreachable);
    }
    Ok(row)
}

/// Parses a PostgreSQL text-format `text[]` literal into raw byte elements.
/// Preserves invalid UTF-8 bytes so callers can validate or repair identifiers faithfully.
pub(crate) fn parse_pg_text_array(raw: &[u8]) -> Result<Vec<Vec<u8>>, PgCatalogErr> {
    if raw.len() < 2 || raw[0] != b'{' || raw[raw.len() - 1] != b'}' {
        return Err(PgCatalogErr::Unreachable);
    }
    let inner = &raw[1..raw.len() - 1];
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < inner.len() {
        if inner[i] == b'"' {
            i += 1;
            let mut elem = Vec::new();
            let mut closed = false;
            while i < inner.len() {
                let b = inner[i];
                i += 1;
                if b == b'\\' {
                    if i >= inner.len() {
                        return Err(PgCatalogErr::Unreachable);
                    }
                    elem.push(inner[i]);
                    i += 1;
                } else if b == b'"' {
                    closed = true;
                    break;
                } else {
                    elem.push(b);
                }
            }
            if !closed {
                return Err(PgCatalogErr::Unreachable);
            }
            out.push(elem);
            if i < inner.len() {
                if inner[i] != b',' {
                    return Err(PgCatalogErr::Unreachable);
                }
                i += 1;
            }
        } else {
            let start = i;
            while i < inner.len() && inner[i] != b',' {
                i += 1;
            }
            let slice = &inner[start..i];
            if slice != b"NULL" {
                out.push(slice.to_vec());
            }
            if i < inner.len() {
                i += 1;
            }
        }
    }
    Ok(out)
}

fn push_ext_stmt(out: &mut BytesMut, sql: &str, params: &[&str]) -> Result<(), PgCatalogErr> {
    frontend::parse("", sql, std::iter::empty::<u32>(), out).map_err(|_| PgCatalogErr::Unreachable)?;
    frontend::bind(
        "",
        "",
        std::iter::empty::<i16>(),
        params.iter().copied(),
        |val, buf| {
            buf.extend_from_slice(val.as_bytes());
            Ok(IsNull::No)
        },
        std::iter::empty::<i16>(),
        out,
    )
    .map_err(|_| PgCatalogErr::Unreachable)?;
    frontend::execute("", 0, out).map_err(|_| PgCatalogErr::Unreachable)?;
    Ok(())
}

/// Hardened `READ ONLY` catalog transaction scoped to `pg_catalog` with lock and statement timeouts.
pub(crate) struct PgTx<'a> {
    stream: &'a mut DbStream,
    state: &'a mut PgSessionState,
    buf: BytesMut,
    healthy: bool,
}

impl<'a> PgTx<'a> {
    /// Opens a `READ ONLY` transaction pinned to `pg_catalog` with bounded lock/statement timeouts
    /// in a single round trip using a constant simple query.
    pub(crate) async fn begin_read_only(stream: &'a mut DbStream, state: &'a mut PgSessionState) -> Result<Self, PgCatalogErr> {
        let mut tx = Self { stream, state, buf: BytesMut::new(), healthy: true };
        tx.exec_simple(BEGIN_READ_ONLY_SQL).await?;
        Ok(tx)
    }

    /// True while the connection stream remained synchronized at `ReadyForQuery` (no I/O or
    /// unexpected protocol error). A server `ErrorResponse` leaves the connection healthy once
    /// drained to `ReadyForQuery`.
    pub(crate) fn is_healthy(&self) -> bool {
        self.healthy
    }

    async fn read_until_ready_bounded(&mut self, max_rows: usize, max_bytes: Option<usize>) -> Result<BoundedRows, PgCatalogErr> {
        let mut rows = Vec::new();
        let mut retained_bytes = 0usize;
        let mut byte_truncated = false;
        let mut query_err: Option<PgCatalogErr> = None;
        loop {
            let (msg, raw) = match read_msg(self.stream, &mut self.buf, TestStep::Query).await {
                Ok(pair) => pair,
                Err(_) => {
                    self.healthy = false;
                    return Err(PgCatalogErr::Unreachable);
                }
            };
            match msg {
                Message::DataRow(_) => {
                    if query_err.is_none() && !byte_truncated && rows.len() < max_rows {
                        match parse_data_row(&raw) {
                            Ok(row) => {
                                if let Some(limit) = max_bytes {
                                    let row_bytes: usize = row.iter().flatten().map(Vec::len).sum();
                                    if retained_bytes.saturating_add(row_bytes) > limit {
                                        byte_truncated = true;
                                        continue;
                                    }
                                    retained_bytes = retained_bytes.saturating_add(row_bytes);
                                }
                                rows.push(row);
                            }
                            Err(err) => {
                                self.healthy = false;
                                return Err(err);
                            }
                        }
                    }
                }
                Message::ErrorResponse(_) => {
                    let fields = parse_error_fields(&raw);
                    if query_err.is_none() {
                        query_err = Some(classify_sqlstate(&fields.sqlstate));
                    }
                }
                Message::ReadyForQuery(rfq) => {
                    self.state.tx_status = rfq.status();
                    break;
                }
                Message::ParameterStatus(ps) => {
                    if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                        self.state.apply_parameter_status(name, val);
                    }
                }
                Message::ParseComplete
                | Message::BindComplete
                | Message::CommandComplete(_)
                | Message::EmptyQueryResponse
                | Message::NoData
                | Message::NoticeResponse(_)
                | Message::RowDescription(_) => {}
                _ => {
                    self.healthy = false;
                    return Err(PgCatalogErr::Unreachable);
                }
            }
        }
        if let Some(err) = query_err {
            return Err(err);
        }
        Ok(BoundedRows { rows, byte_truncated })
    }

    async fn exec_simple(&mut self, sql: &str) -> Result<(), PgCatalogErr> {
        let mut out = BytesMut::new();
        frontend::query(sql, &mut out).map_err(|_| PgCatalogErr::Unreachable)?;
        if write_buf(self.stream, &out, TestStep::Query).await.is_err() {
            self.healthy = false;
            return Err(PgCatalogErr::Unreachable);
        }
        let _ = self.read_until_ready_bounded(0, None).await?;
        Ok(())
    }

    /// Runs a single parameterized statement via the extended protocol (text params and results).
    /// Reads until `ReadyForQuery`; stores at most `max_rows` rows.
    pub(crate) async fn query_params(&mut self, sql: &str, params: &[&str], max_rows: usize) -> Result<Vec<RawRow>, PgCatalogErr> {
        let mut out = BytesMut::new();
        push_ext_stmt(&mut out, sql, params)?;
        frontend::sync(&mut out);
        if write_buf(self.stream, &out, TestStep::Query).await.is_err() {
            self.healthy = false;
            return Err(PgCatalogErr::Unreachable);
        }
        Ok(self.read_until_ready_bounded(max_rows, None).await?.rows)
    }

    /// Pipelines `SAVEPOINT fugue_cat`, the parameterized query, and `RELEASE SAVEPOINT fugue_cat`
    /// in a single round trip. If the server refuses for insufficient privilege (`42501`), PG skips
    /// `RELEASE` until `Sync`; we then roll back and release the savepoint so the transaction
    /// stays healthy and return `Ok(None)`. Any other error propagates immediately.
    pub(crate) async fn query_optional(
        &mut self,
        sql: &str,
        params: &[&str],
        max_rows: usize,
    ) -> Result<Option<Vec<RawRow>>, PgCatalogErr> {
        Ok(self.query_optional_inner(sql, params, max_rows, None).await?.map(|b| b.rows))
    }

    /// Like [`Self::query_optional`], stopping row retention once retained payload bytes would
    /// exceed `max_bytes` while continuing to drain the stream to `ReadyForQuery`.
    pub(crate) async fn query_optional_bounded(
        &mut self,
        sql: &str,
        params: &[&str],
        max_rows: usize,
        max_bytes: usize,
    ) -> Result<Option<BoundedRows>, PgCatalogErr> {
        self.query_optional_inner(sql, params, max_rows, Some(max_bytes)).await
    }

    async fn query_optional_inner(
        &mut self,
        sql: &str,
        params: &[&str],
        max_rows: usize,
        max_bytes: Option<usize>,
    ) -> Result<Option<BoundedRows>, PgCatalogErr> {
        let mut out = BytesMut::new();
        push_ext_stmt(&mut out, "SAVEPOINT fugue_cat", &[])?;
        push_ext_stmt(&mut out, sql, params)?;
        push_ext_stmt(&mut out, "RELEASE SAVEPOINT fugue_cat", &[])?;
        frontend::sync(&mut out);
        if write_buf(self.stream, &out, TestStep::Query).await.is_err() {
            self.healthy = false;
            return Err(PgCatalogErr::Unreachable);
        }
        match self.read_until_ready_bounded(max_rows, max_bytes).await {
            Ok(res) => Ok(Some(res)),
            Err(PgCatalogErr::PermissionDenied) => {
                self.exec_simple(ROLLBACK_SAVEPOINT_SQL).await?;
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    /// Pipelines `SAVEPOINT fugue_cat; SET LOCAL jit = off; RELEASE SAVEPOINT fugue_cat` so large
    /// inheritance lookups avoid JIT compilation overhead. Tolerates servers that lack the `jit`
    /// setting by rolling back the savepoint when the stream remains healthy.
    pub(crate) async fn try_disable_jit(&mut self) -> Result<(), PgCatalogErr> {
        let mut out = BytesMut::new();
        push_ext_stmt(&mut out, "SAVEPOINT fugue_cat", &[])?;
        push_ext_stmt(&mut out, "SET LOCAL jit = off", &[])?;
        push_ext_stmt(&mut out, "RELEASE SAVEPOINT fugue_cat", &[])?;
        frontend::sync(&mut out);
        if write_buf(self.stream, &out, TestStep::Query).await.is_err() {
            self.healthy = false;
            return Err(PgCatalogErr::Unreachable);
        }
        match self.read_until_ready_bounded(0, None).await {
            Ok(_) => Ok(()),
            Err(PgCatalogErr::Timeout) => Err(PgCatalogErr::Timeout),
            Err(_) if self.healthy => {
                self.exec_simple(ROLLBACK_SAVEPOINT_SQL).await?;
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    /// Commits the `READ ONLY` transaction and reports whether the server is back to idle (`'I'`).
    pub(crate) async fn commit(&mut self) -> Result<bool, PgCatalogErr> {
        self.exec_simple("COMMIT").await?;
        Ok(self.healthy && self.state.tx_status == b'I')
    }

    /// Rolls back the transaction and reports whether the server is back to idle (`'I'`).
    pub(crate) async fn rollback(&mut self) -> Result<bool, PgCatalogErr> {
        self.exec_simple("ROLLBACK").await?;
        Ok(self.healthy && self.state.tx_status == b'I')
    }
}
