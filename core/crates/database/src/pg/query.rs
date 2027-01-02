//! Extended-protocol PostgreSQL query runner and resumable row reader.
//!
//! User SQL always runs one statement at a time with Parse, Bind, Describe, Execute, Flush, then
//! exactly one Sync once replies show whether COPY began — never the simple Query message.

use std::fmt;
use std::sync::{Arc, Mutex};

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use tokio_util::bytes::BytesMut;

use crate::pg::stream::{read_query_frame, QueryFrame, StreamedRow};
use crate::pg::types::type_name;
use crate::pg::value::ResultColumn;
use crate::pg::wire::{parse_command_tag_rows_affected, parse_error_fields, parse_notice_checked, parse_row_description};
use crate::pg::PgSessionState;
use crate::scrub::scrub_checked;
use crate::session::cells::CellStore;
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
    pub message_truncated: bool,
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
        Self {
            error_code: Code::DatabaseQueryFailed,
            sql_state: String::new(),
            message: message.into(),
            message_truncated: false,
            position: 0,
        }
    }

    pub(crate) fn canceled() -> Self {
        Self { error_code: Code::Canceled, sql_state: String::new(), message: String::new(), message_truncated: false, position: 0 }
    }

    pub(crate) fn warning_required() -> Self {
        Self {
            error_code: Code::DatabaseWarningRequired,
            sql_state: String::new(),
            message: String::new(),
            message_truncated: false,
            position: 0,
        }
    }

    pub(crate) fn unreachable() -> Self {
        Self {
            error_code: Code::DatabaseUnreachable,
            sql_state: String::new(),
            message: String::new(),
            message_truncated: false,
            position: 0,
        }
    }
}

/// Result of reading one row from [`PgRowReader::next_row`] or [`PgRowReader::next_batch_row`].
pub(crate) enum NextRow {
    Row(StreamedRow),
    Oversized,
    Suspended,
    End,
}

/// Resumable reader for one extended-protocol PostgreSQL statement or portal cursor.
pub(crate) struct PgRowReader {
    pub(crate) columns: Vec<ResultColumn>,
    pub(crate) field_sources: Vec<(u32, i16)>,
    pub(super) col_oids: Vec<u32>,
    pub(crate) notices: Vec<String>,
    pub(crate) notices_truncated: Vec<bool>,
    pub(crate) rows_affected: i64,
    pub(crate) has_rows_affected: bool,
    pub(crate) error: Option<StatementError>,
    /// True once `RowDescription` has been received (even with zero columns).
    pub(crate) has_row_desc: bool,
    /// True once `ReadyForQuery` has been read (or a transport failure ended the stream).
    pub(crate) done: bool,
    /// True once `CommandComplete` or `ErrorResponse` ended portal row emission.
    pub(crate) portal_exhausted: bool,
    pub(super) sync_sent: bool,
    pub(super) copy_refused: bool,
    pub(super) copy_out_active: bool,
    pub(super) buf: BytesMut,
}

impl PgRowReader {
    pub(super) fn new() -> Self {
        Self {
            columns: Vec::new(),
            field_sources: Vec::new(),
            col_oids: Vec::new(),
            notices: Vec::new(),
            notices_truncated: Vec::new(),
            rows_affected: 0,
            has_rows_affected: false,
            error: None,
            has_row_desc: false,
            done: false,
            portal_exhausted: false,
            sync_sent: false,
            copy_refused: false,
            copy_out_active: false,
            buf: BytesMut::new(),
        }
    }

    pub(super) fn push_notice(&mut self, raw: &[u8], password: &[u8]) {
        if self.notices.len() < MAX_NOTICES {
            let (text, cut) = parse_notice_checked(raw, password);
            self.notices.push(text);
            self.notices_truncated.push(cut);
        }
    }

    pub(super) fn record_error(&mut self, raw: &[u8], password: &[u8]) {
        let fields = parse_error_fields(raw);
        let code = if self.copy_refused {
            Code::DatabaseQueryFailed
        } else if fields.sqlstate == "57014" {
            Code::Canceled
        } else {
            Code::DatabaseQueryFailed
        };
        if self.error.is_none() || (self.copy_refused && self.error.as_ref().is_some_and(|e| e.message.is_empty())) {
            let (message, message_truncated) = scrub_checked(&fields.message, password);
            self.error = Some(StatementError {
                error_code: code,
                sql_state: fields.sqlstate,
                message,
                message_truncated,
                position: fields.position,
            });
        }
    }

    pub(super) fn record_command_complete(&mut self, tag: &str) {
        if let Some(count) = parse_command_tag_rows_affected(tag) {
            self.rows_affected = count;
            self.has_rows_affected = self.columns.is_empty();
        }
    }

    pub(super) async fn send_sync_once(&mut self, stream: &mut DbStream) -> Result<(), WireErr> {
        if self.sync_sent {
            return Ok(());
        }
        self.sync_sent = true;
        let mut out = BytesMut::new();
        frontend::sync(&mut out);
        stream.write_all_flush(&out).await.map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))
    }

    /// Sends Parse, Bind (text result format), Describe(Portal), Execute(0), Flush and sends
    /// exactly one Sync once the replies show whether COPY began. Returns any already-recorded
    /// server `ErrorResponse` alongside a transport error so FATAL errors are preserved.
    pub(crate) async fn start(
        stream: &mut DbStream,
        state: &mut PgSessionState,
        sql: &str,
        params: &[String],
        password: &[u8],
    ) -> Result<Self, (Option<StatementError>, WireErr)> {
        let mut out = BytesMut::new();
        frontend::parse("", sql, std::iter::empty::<u32>(), &mut out)
            .map_err(|_| (None, WireErr::new(TestStep::Query, Code::DatabaseQueryFailed)))?;
        frontend::bind(
            "",
            "",
            std::iter::repeat_n(0i16, params.len()),
            params.iter(),
            |v, buf| {
                buf.extend_from_slice(v.as_bytes());
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(postgres_protocol::IsNull::No)
            },
            [0i16],
            &mut out,
        )
        .map_err(|_| (None, WireErr::new(TestStep::Query, Code::DatabaseQueryFailed)))?;
        frontend::describe(b'P', "", &mut out).map_err(|_| (None, WireErr::new(TestStep::Query, Code::DatabaseQueryFailed)))?;
        frontend::execute("", 0, &mut out).map_err(|_| (None, WireErr::new(TestStep::Query, Code::DatabaseQueryFailed)))?;
        // Never batch Sync with Execute: on an early COPY error (view/trigger), PostgreSQL answers
        // a batched Sync and ignores CopyFail, desyncing the connection on a second Sync.
        frontend::flush(&mut out);
        stream.write_all_flush(&out).await.map_err(|_| (None, WireErr::new(TestStep::Query, Code::DatabaseUnreachable)))?;

        let mut reader = Self::new();
        while !reader.done {
            let frame = match read_query_frame(stream, &reader.col_oids, &mut reader.buf, None, None).await {
                Ok(frame) => frame,
                Err(err) => return Err((reader.error.take(), err)),
            };
            match frame {
                QueryFrame::DataRow(_) => {
                    return Err((reader.error.take(), WireErr::new(TestStep::Query, Code::DatabaseUnreachable)));
                }
                QueryFrame::CopyData => {
                    if !reader.copy_out_active && !reader.copy_refused {
                        return Err((reader.error.take(), WireErr::new(TestStep::Query, Code::DatabaseUnreachable)));
                    }
                }
                QueryFrame::CopyBothResponse => {
                    if let Err(err) = reader.refuse_copy_in(stream, "COPY BOTH is not supported").await {
                        return Err((reader.error.take(), err));
                    }
                }
                QueryFrame::Message(msg, raw) => match reader.handle_start_msg(stream, state, msg, &raw, password).await {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(err) => return Err((reader.error.take(), err)),
                },
            }
        }
        Ok(reader)
    }

    pub(super) async fn refuse_copy_in(&mut self, stream: &mut DbStream, msg: &str) -> Result<(), WireErr> {
        self.copy_refused = true;
        if self.error.is_none() {
            self.error = Some(StatementError::query_failed(msg));
        }
        let mut out = BytesMut::new();
        frontend::copy_fail(msg, &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
        if !self.sync_sent {
            self.sync_sent = true;
            frontend::sync(&mut out);
        }
        stream.write_all_flush(&out).await.map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))
    }

    pub(super) async fn handle_start_msg(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        msg: Message,
        raw: &[u8],
        password: &[u8],
    ) -> Result<bool, WireErr> {
        match msg {
            Message::ParseComplete
            | Message::BindComplete
            | Message::ParameterDescription(_)
            | Message::NotificationResponse(_)
            | Message::NoData => {}
            Message::ParameterStatus(ps) => {
                if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                    state.apply_parameter_status(name, val);
                }
            }
            Message::NoticeResponse(_) => self.push_notice(raw, password),
            Message::RowDescription(_) => {
                let descs = parse_row_description(raw)?;
                self.has_row_desc = true;
                self.col_oids = descs.iter().map(|d| d.type_oid).collect();
                self.field_sources = descs.iter().map(|d| (d.table_oid, d.attr_num)).collect();
                self.columns = descs.into_iter().map(|d| ResultColumn::basic(d.name, type_name(d.type_oid).into_owned())).collect();
                self.send_sync_once(stream).await?;
                return Ok(true);
            }
            Message::EmptyQueryResponse => {
                self.send_sync_once(stream).await?;
            }
            Message::CommandComplete(cc) => {
                if let Ok(tag) = cc.tag() {
                    self.record_command_complete(tag);
                }
                self.send_sync_once(stream).await?;
            }
            Message::CopyInResponse(_) => {
                self.refuse_copy_in(stream, "COPY FROM STDIN is not supported").await?;
            }
            Message::CopyOutResponse(_) => {
                self.copy_out_active = true;
                if self.error.is_none() {
                    self.error = Some(StatementError::query_failed("COPY TO STDOUT is not supported"));
                }
                self.send_sync_once(stream).await?;
            }
            Message::CopyDone => {
                self.copy_out_active = false;
            }
            Message::ErrorResponse(_) => {
                self.record_error(raw, password);
                self.send_sync_once(stream).await?;
            }
            Message::ReadyForQuery(rfq) => {
                state.tx_status = rfq.status();
                self.done = true;
            }
            _ => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
        }
        Ok(false)
    }

    /// Reads the next row, returning [`NextRow::End`] once `ReadyForQuery` ends the stream,
    /// or [`NextRow::Oversized`] when the row exceeded `max_row_bytes` (or was drained with `None`).
    pub(crate) async fn next_row(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        password: &[u8],
        max_row_bytes: Option<usize>,
        cell_store: Option<&Arc<Mutex<CellStore>>>,
    ) -> Result<NextRow, WireErr> {
        if self.done {
            return Ok(NextRow::End);
        }
        loop {
            match read_query_frame(stream, &self.col_oids, &mut self.buf, max_row_bytes, cell_store).await? {
                QueryFrame::DataRow(Some(row)) => return Ok(NextRow::Row(row)),
                QueryFrame::DataRow(None) => return Ok(NextRow::Oversized),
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
                        return Ok(NextRow::End);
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
            let _ = self.next_row(stream, state, password, None, None).await?;
        }
        Ok(())
    }
}
