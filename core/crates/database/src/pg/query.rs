//! Extended-protocol PostgreSQL query runner and resumable row reader.
//!
//! User SQL always runs one statement at a time with Parse, Bind, Describe, Execute, Sync and
//! text-format results — never the simple Query message.

use std::fmt;

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use tokio_util::bytes::BytesMut;

use crate::pg::stream::{read_query_frame, QueryFrame};
use crate::pg::types::type_name;
use crate::pg::value::{DbValue, ResultColumn};
use crate::pg::wire::{parse_command_tag_rows_affected, parse_error_fields, parse_notice, parse_row_description};
use crate::pg::PgSessionState;
use crate::scrub::scrub;
use crate::testconn::TestStep;
use crate::transport::{DbStream, WireErr};

/// Maximum number of notices kept per statement (Rule 10).
pub(crate) const MAX_NOTICES: usize = 20;

/// A statement error from the server, a COPY refusal, or a transport failure.
/// `Debug` omits `message` so untrusted server text never reaches logs or debug output (Rule 9).
#[derive(Clone, PartialEq, Eq)]
pub struct StatementError {
    pub error_code: Code,
    pub sql_state: String,
    pub message: String,
    pub position: u32,
}

impl fmt::Debug for StatementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StatementError")
            .field("error_code", &self.error_code)
            .field("sql_state", &self.sql_state)
            .field("position", &self.position)
            .finish_non_exhaustive()
    }
}

impl StatementError {
    pub(crate) fn query_failed(message: impl Into<String>) -> Self {
        Self { error_code: Code::DatabaseQueryFailed, sql_state: String::new(), message: message.into(), position: 0 }
    }

    pub(crate) fn canceled() -> Self {
        Self { error_code: Code::Canceled, sql_state: String::new(), message: String::new(), position: 0 }
    }

    pub(crate) fn warning_required() -> Self {
        Self { error_code: Code::DatabaseWarningRequired, sql_state: String::new(), message: String::new(), position: 0 }
    }

    pub(crate) fn unreachable() -> Self {
        Self { error_code: Code::DatabaseUnreachable, sql_state: String::new(), message: String::new(), position: 0 }
    }
}

/// Resumable reader for one extended-protocol PostgreSQL statement.
/// Part 3b can stop between `next_row` calls and resume later as a cursor.
pub(crate) struct PgRowReader {
    pub(crate) columns: Vec<ResultColumn>,
    col_oids: Vec<u32>,
    pub(crate) notices: Vec<String>,
    pub(crate) rows_affected: i64,
    pub(crate) has_rows_affected: bool,
    pub(crate) error: Option<StatementError>,
    /// True once `ReadyForQuery` has been read (or a transport failure ended the stream).
    pub(crate) done: bool,
    copy_refused: bool,
    copy_out_active: bool,
    buf: BytesMut,
}

impl PgRowReader {
    fn new() -> Self {
        Self {
            columns: Vec::new(),
            col_oids: Vec::new(),
            notices: Vec::new(),
            rows_affected: 0,
            has_rows_affected: false,
            error: None,
            done: false,
            copy_refused: false,
            copy_out_active: false,
            buf: BytesMut::new(),
        }
    }

    fn push_notice(&mut self, raw: &[u8], password: &[u8]) {
        if self.notices.len() < MAX_NOTICES {
            self.notices.push(parse_notice(raw, password));
        }
    }

    fn record_error(&mut self, raw: &[u8], password: &[u8]) {
        let fields = parse_error_fields(raw);
        let code = if self.copy_refused {
            Code::DatabaseQueryFailed
        } else if fields.sqlstate == "57014" {
            Code::Canceled
        } else {
            Code::DatabaseQueryFailed
        };
        if self.error.is_none() || (self.copy_refused && self.error.as_ref().is_some_and(|e| e.message.is_empty())) {
            self.error = Some(StatementError {
                error_code: code,
                sql_state: fields.sqlstate,
                message: scrub(&fields.message, password),
                position: fields.position,
            });
        }
    }

    fn record_command_complete(&mut self, tag: &str) {
        if let Some(count) = parse_command_tag_rows_affected(tag) {
            self.rows_affected = count;
            self.has_rows_affected = self.columns.is_empty();
        }
    }

    /// Sends Parse, Bind (text result format), Describe(Portal), Execute(0), Sync and reads
    /// until rows may begin (`RowDescription` + `BindComplete` / `Execute`), or until
    /// `ReadyForQuery` when the statement produces no row stream or fails.
    pub(crate) async fn start(stream: &mut DbStream, state: &mut PgSessionState, sql: &str, password: &[u8]) -> Result<Self, WireErr> {
        let mut out = BytesMut::new();
        frontend::parse("", sql, std::iter::empty::<u32>(), &mut out)
            .map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseQueryFailed))?;
        frontend::bind("", "", std::iter::empty::<i16>(), std::iter::empty::<&[u8]>(), |_, _| unreachable!(), [0i16], &mut out)
            .map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseQueryFailed))?;
        frontend::describe(b'P', "", &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseQueryFailed))?;
        frontend::execute("", 0, &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseQueryFailed))?;
        frontend::sync(&mut out);
        stream.write_all_flush(&out).await.map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;

        let mut reader = Self::new();
        let mut saw_row_desc = false;
        while !reader.done {
            match read_query_frame(stream, &reader.col_oids, &mut reader.buf).await? {
                QueryFrame::DataRow(row) => {
                    // Unexpected DataRow before RowDescription is a protocol error.
                    let _ = row;
                    return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable));
                }
                QueryFrame::CopyData => {
                    if !reader.copy_out_active && !reader.copy_refused {
                        return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable));
                    }
                }
                QueryFrame::CopyBothResponse => {
                    reader.refuse_copy_in(stream, "COPY BOTH is not supported").await?;
                }
                QueryFrame::Message(msg, raw) => {
                    let stop = reader.handle_start_msg(stream, state, msg, &raw, password, &mut saw_row_desc).await?;
                    if stop {
                        break;
                    }
                }
            }
        }
        Ok(reader)
    }

    async fn refuse_copy_in(&mut self, stream: &mut DbStream, msg: &str) -> Result<(), WireErr> {
        self.copy_refused = true;
        if self.error.is_none() {
            self.error = Some(StatementError::query_failed(msg));
        }
        let mut out = BytesMut::new();
        frontend::copy_fail(msg, &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
        // PostgreSQL silently skips the batched Sync while in COPY-IN mode, so a fresh Sync is
        // required after CopyFail before ReadyForQuery is emitted.
        frontend::sync(&mut out);
        stream.write_all_flush(&out).await.map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))
    }

    async fn handle_start_msg(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        msg: Message,
        raw: &[u8],
        password: &[u8],
        saw_row_desc: &mut bool,
    ) -> Result<bool, WireErr> {
        match msg {
            Message::ParseComplete | Message::BindComplete | Message::ParameterDescription(_) | Message::NotificationResponse(_) => {}
            Message::ParameterStatus(ps) => {
                if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                    state.apply_parameter_status(name, val);
                }
            }
            Message::NoticeResponse(_) => self.push_notice(raw, password),
            Message::RowDescription(_) => {
                let descs = parse_row_description(raw)?;
                self.col_oids = descs.iter().map(|d| d.type_oid).collect();
                self.columns =
                    descs.into_iter().map(|d| ResultColumn { name: d.name, type_name: type_name(d.type_oid).into_owned() }).collect();
                *saw_row_desc = true;
                return Ok(true);
            }
            Message::NoData | Message::EmptyQueryResponse => {}
            Message::CommandComplete(cc) => {
                if let Ok(tag) = cc.tag() {
                    self.record_command_complete(tag);
                }
            }
            Message::CopyInResponse(_) => {
                self.refuse_copy_in(stream, "COPY FROM STDIN is not supported").await?;
            }
            Message::CopyOutResponse(_) => {
                self.copy_out_active = true;
                if self.error.is_none() {
                    self.error = Some(StatementError::query_failed("COPY TO STDOUT is not supported"));
                }
            }
            Message::CopyDone => {
                self.copy_out_active = false;
            }
            Message::ErrorResponse(_) => self.record_error(raw, password),
            Message::ReadyForQuery(rfq) => {
                state.tx_status = rfq.status();
                self.done = true;
                let _ = *saw_row_desc;
            }
            _ => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
        }
        Ok(false)
    }

    /// Reads the next row, returning `Ok(None)` once `CommandComplete` / `ErrorResponse` /
    /// `ReadyForQuery` ends the row stream. Wait-free between rows for future cursor paging.
    pub(crate) async fn next_row(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        password: &[u8],
    ) -> Result<Option<Vec<DbValue>>, WireErr> {
        if self.done {
            return Ok(None);
        }
        loop {
            match read_query_frame(stream, &self.col_oids, &mut self.buf).await? {
                QueryFrame::DataRow(row) => return Ok(Some(row)),
                QueryFrame::CopyData => {
                    if !self.copy_out_active && !self.copy_refused {
                        return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable));
                    }
                }
                QueryFrame::CopyBothResponse => {
                    self.refuse_copy_in(stream, "COPY BOTH is not supported").await?;
                }
                QueryFrame::Message(msg, raw) => match msg {
                    Message::ParameterStatus(ps) => {
                        if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                            state.apply_parameter_status(name, val);
                        }
                    }
                    Message::NoticeResponse(_) => self.push_notice(&raw, password),
                    Message::NotificationResponse(_) => {}
                    Message::CommandComplete(cc) => {
                        if let Ok(tag) = cc.tag() {
                            self.record_command_complete(tag);
                        }
                    }
                    Message::ErrorResponse(_) => self.record_error(&raw, password),
                    Message::ReadyForQuery(rfq) => {
                        state.tx_status = rfq.status();
                        self.done = true;
                        return Ok(None);
                    }
                    _ => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
                },
            }
        }
    }

    /// Discards all remaining frames until `ReadyForQuery` so the connection stays synchronized.
    pub(crate) async fn drain_to_ready(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        password: &[u8],
    ) -> Result<(), WireErr> {
        while !self.done {
            let _ = self.next_row(stream, state, password).await?;
        }
        Ok(())
    }
}
