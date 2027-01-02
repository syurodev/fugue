//! Portal-based cursor paging helpers on [`PgRowReader`] (FUG-672 part 3b, Rules 1–3).
//!
//! Sends `Parse`, `Bind`, `Describe('P', "")`, `Flush` (no `Execute`, no `Sync`). If the statement
//! returns rows (`RowDescription`), pages are fetched with `Execute(n) + Flush`, reading to
//! `PortalSuspended` or `CommandComplete` so no unread rows remain on the socket (avoiding the
//! SSH 20 s stall timeout). Closing a cursor sends `Close('P', "") + Sync` and reads to
//! `ReadyForQuery`, committing implicit autocommit transactions while preserving `BEGIN` (`'T'`).

use std::sync::{Arc, Mutex};

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use postgres_protocol::message::frontend;
use tokio_util::bytes::BytesMut;

use crate::pg::query::{NextRow, PgRowReader, StatementError};
use crate::pg::stream::{read_query_frame, QueryFrame};
use crate::pg::types::type_name;
use crate::pg::value::ResultColumn;
use crate::pg::wire::parse_row_description;
use crate::pg::PgSessionState;
use crate::session::cells::CellStore;
use crate::testconn::TestStep;
use crate::transport::{DbStream, WireErr};

impl PgRowReader {
    /// Opens an unnamed portal for a read statement without executing or syncing.
    /// If the server replies `NoData` (no row set), falls back to `Execute(0) + Flush` and completes
    /// through the standard start loop so COPY/command/error handling stays identical.
    pub(crate) async fn start_portal(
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
        frontend::flush(&mut out);
        stream.write_all_flush(&out).await.map_err(|_| (None, WireErr::new(TestStep::Query, Code::DatabaseUnreachable)))?;

        let mut reader = Self::new();
        let mut fallback_execute = false;
        while !reader.done {
            let frame = match read_query_frame(stream, &reader.col_oids, &mut reader.buf, None, None).await {
                Ok(f) => f,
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
                QueryFrame::Message(msg, raw) if !fallback_execute => match msg {
                    Message::ParseComplete
                    | Message::BindComplete
                    | Message::ParameterDescription(_)
                    | Message::NotificationResponse(_) => {}
                    Message::ParameterStatus(ps) => {
                        if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                            state.apply_parameter_status(name, val);
                        }
                    }
                    Message::NoticeResponse(_) => reader.push_notice(&raw, password),
                    Message::RowDescription(_) => {
                        let descs = parse_row_description(&raw).map_err(|err| (reader.error.take(), err))?;
                        reader.col_oids = descs.iter().map(|d| d.type_oid).collect();
                        reader.field_sources = descs.iter().map(|d| (d.table_oid, d.attr_num)).collect();
                        reader.columns =
                            descs.into_iter().map(|d| ResultColumn::basic(d.name, type_name(d.type_oid).into_owned())).collect();
                        return Ok(reader);
                    }
                    Message::NoData => {
                        let mut exec = BytesMut::new();
                        frontend::execute("", 0, &mut exec)
                            .map_err(|_| (None, WireErr::new(TestStep::Query, Code::DatabaseQueryFailed)))?;
                        frontend::flush(&mut exec);
                        if let Err(err) = stream.write_all_flush(&exec).await {
                            let _ = err;
                            return Err((reader.error.take(), WireErr::new(TestStep::Query, Code::DatabaseUnreachable)));
                        }
                        fallback_execute = true;
                    }
                    Message::ErrorResponse(_) => {
                        reader.record_error(&raw, password);
                        if let Err(err) = reader.send_sync_once(stream).await {
                            return Err((reader.error.take(), err));
                        }
                        fallback_execute = true;
                    }
                    Message::ReadyForQuery(rfq) => {
                        state.tx_status = rfq.status();
                        reader.done = true;
                    }
                    _ => return Err((reader.error.take(), WireErr::new(TestStep::Query, Code::DatabaseUnreachable))),
                },
                QueryFrame::Message(msg, raw) => match reader.handle_start_msg(stream, state, msg, &raw, password).await {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(err) => return Err((reader.error.take(), err)),
                },
            }
        }
        Ok(reader)
    }

    /// Requests up to `max_rows` from the open portal without sending `Sync`.
    pub(crate) async fn send_execute_batch(&mut self, stream: &mut DbStream, max_rows: i32) -> Result<(), WireErr> {
        let mut out = BytesMut::new();
        frontend::execute("", max_rows, &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseQueryFailed))?;
        frontend::flush(&mut out);
        stream.write_all_flush(&out).await.map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))
    }

    /// Reads one frame from an active portal `Execute(n)` batch.
    pub(crate) async fn next_batch_row(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        password: &[u8],
        max_row_bytes: Option<usize>,
        cell_store: Option<&Arc<Mutex<CellStore>>>,
    ) -> Result<NextRow, WireErr> {
        if self.done || self.portal_exhausted {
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
                    Message::PortalSuspended => return Ok(NextRow::Suspended),
                    Message::CommandComplete(cc) => {
                        if let Ok(tag) = cc.tag() {
                            self.record_command_complete(tag);
                        }
                        self.portal_exhausted = true;
                        return Ok(NextRow::End);
                    }
                    Message::ErrorResponse(_) => {
                        self.record_error(&raw, password);
                        self.portal_exhausted = true;
                        self.send_sync_once(stream).await?;
                        self.drain_to_ready(stream, state, password).await?;
                        return Ok(NextRow::End);
                    }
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

    /// Executes an already-described portal with `Execute(0) + Sync` and drains to `ReadyForQuery`
    /// so statements whose metadata exceeded the response budget still execute (PR #780 item 8).
    pub(crate) async fn execute_and_drain_portal(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        password: &[u8],
    ) -> Result<(), WireErr> {
        if self.done {
            return Ok(());
        }
        let mut out = BytesMut::new();
        frontend::execute("", 0, &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
        if !self.sync_sent {
            self.sync_sent = true;
            frontend::sync(&mut out);
        }
        stream.write_all_flush(&out).await.map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
        self.drain_to_ready(stream, state, password).await
    }

    /// Closes the unnamed portal with `Close('P', "") + Sync` and reads until `ReadyForQuery`.
    pub(crate) async fn close_portal(&mut self, stream: &mut DbStream, state: &mut PgSessionState, password: &[u8]) -> Result<(), WireErr> {
        if self.done {
            return Ok(());
        }
        if !self.sync_sent {
            self.sync_sent = true;
            let mut out = BytesMut::new();
            frontend::close(b'P', "", &mut out).map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
            frontend::sync(&mut out);
            stream.write_all_flush(&out).await.map_err(|_| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
        }
        while !self.done {
            match read_query_frame(stream, &self.col_oids, &mut self.buf, None, None).await? {
                QueryFrame::DataRow(_) | QueryFrame::CopyData => {}
                QueryFrame::CopyBothResponse => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
                QueryFrame::Message(msg, raw) => match msg {
                    Message::CloseComplete | Message::NotificationResponse(_) => {}
                    Message::ParameterStatus(ps) => {
                        if let (Ok(name), Ok(val)) = (ps.name(), ps.value()) {
                            state.apply_parameter_status(name, val);
                        }
                    }
                    Message::NoticeResponse(_) => self.push_notice(&raw, password),
                    Message::ErrorResponse(_) => self.record_error(&raw, password),
                    Message::ReadyForQuery(rfq) => {
                        state.tx_status = rfq.status();
                        self.done = true;
                    }
                    _ => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
                },
            }
        }
        Ok(())
    }
}
