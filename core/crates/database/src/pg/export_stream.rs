//! Streaming PostgreSQL `DataRow` reader for exports.
//!
//! Reads text cells whole up to [`MAX_EXPORT_CELL_BYTES`] (16 MiB) and bytea cells whole as
//! lowercase hex (up to 16 MiB decoded). Frames larger than [`MAX_EXPORT_ROW_FRAME_BYTES`] or any
//! cell over the cap are drained cleanly and reported as [`NextExportRow::TooLarge`] so memory
//! stays bounded and the connection remains synchronized.

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::bytes::BytesMut;

use crate::export::{MAX_EXPORT_CELL_BYTES, MAX_EXPORT_ROW_FRAME_BYTES};
use crate::pg::query::PgRowReader;
use crate::pg::value::{encode_cell, hex_nibble, DbValue, DbValueKind};
use crate::pg::wire::{read_message_body, MAX_PG_MESSAGE_BYTES};
use crate::pg::PgSessionState;
use crate::testconn::TestStep;
use crate::transport::{DbStream, WireErr};

const STREAM_CHUNK_BYTES: usize = 8 * 1024;
const BYTEA_OID: u32 = 17;

/// Result of reading one row during an export.
pub(crate) enum NextExportRow {
    Row(Vec<DbValue>),
    CellTooLarge,
    RowTooLarge,
    End,
}

enum RowRead {
    Row(Vec<DbValue>),
    CellTooLarge,
    RowTooLarge,
}

fn bad_proto() -> WireErr {
    WireErr::new(TestStep::Query, Code::DatabaseUnreachable)
}

async fn drain_bytes<S: AsyncRead + Unpin>(stream: &mut S, mut remaining: usize, scratch: &mut [u8]) -> Result<(), WireErr> {
    while remaining > 0 {
        let take = remaining.min(scratch.len());
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        remaining -= take;
    }
    Ok(())
}

async fn read_full_bytes<S: AsyncRead + Unpin>(stream: &mut S, cell_len: usize, scratch: &mut [u8]) -> Result<Option<Vec<u8>>, WireErr> {
    let mut out = Vec::with_capacity(cell_len.min(STREAM_CHUNK_BYTES));
    let mut remaining = cell_len;
    while remaining > 0 {
        let take = remaining.min(scratch.len());
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        out.extend_from_slice(&scratch[..take]);
        remaining -= take;
    }
    Ok(Some(out))
}

fn decode_text_cell(oid: u32, raw: Vec<u8>) -> Option<DbValue> {
    let full_len = raw.len();
    let s = match String::from_utf8(raw) {
        Ok(s) => s,
        Err(err) => {
            let lossy = String::from_utf8_lossy(err.as_bytes());
            if lossy.len() > MAX_EXPORT_CELL_BYTES {
                return None;
            }
            lossy.into_owned()
        }
    };
    let val = encode_cell(oid, s.as_bytes(), full_len);
    if val.truncated {
        Some(DbValue {
            kind: val.kind,
            bool_value: false,
            int_value: 0,
            text: s,
            length: i64::try_from(full_len).unwrap_or(i64::MAX),
            truncated: false,
        })
    } else {
        Some(val)
    }
}

async fn read_export_bytea<S: AsyncRead + Unpin>(stream: &mut S, cell_len: usize, scratch: &mut [u8]) -> Result<Option<DbValue>, WireErr> {
    if cell_len < 2 || !(cell_len - 2).is_multiple_of(2) {
        if cell_len > MAX_EXPORT_CELL_BYTES {
            drain_bytes(stream, cell_len, scratch).await?;
            return Ok(None);
        }
        let raw = read_full_bytes(stream, cell_len, scratch).await?.unwrap_or_default();
        return Ok(decode_text_cell(0, raw));
    }
    let decoded_len = (cell_len - 2) / 2;
    if decoded_len > MAX_EXPORT_CELL_BYTES {
        drain_bytes(stream, cell_len, scratch).await?;
        return Ok(None);
    }
    let mut lead = [0u8; 2];
    stream.read_exact(&mut lead).await.map_err(|_| bad_proto())?;
    let mut remaining = cell_len - 2;
    if lead != *b"\\x" {
        if cell_len > MAX_EXPORT_CELL_BYTES {
            drain_bytes(stream, remaining, scratch).await?;
            return Ok(None);
        }
        let mut raw = Vec::with_capacity(cell_len.min(STREAM_CHUNK_BYTES));
        raw.extend_from_slice(&lead);
        while remaining > 0 {
            let take = remaining.min(scratch.len());
            stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
            raw.extend_from_slice(&scratch[..take]);
            remaining -= take;
        }
        return Ok(decode_text_cell(0, raw));
    }

    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(remaining.min(STREAM_CHUNK_BYTES));
    let mut valid_hex = true;
    while remaining > 0 {
        let take = remaining.min(scratch.len());
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        if valid_hex {
            for &b in &scratch[..take] {
                if let Some(n) = hex_nibble(b) {
                    hex.push(HEX[n as usize] as char);
                } else {
                    valid_hex = false;
                    break;
                }
            }
        }
        remaining -= take;
    }
    if valid_hex {
        Ok(Some(DbValue {
            kind: DbValueKind::Binary,
            bool_value: false,
            int_value: 0,
            text: hex,
            length: i64::try_from(decoded_len).unwrap_or(i64::MAX),
            truncated: false,
        }))
    } else if cell_len > MAX_EXPORT_CELL_BYTES {
        Ok(None)
    } else {
        Ok(Some(DbValue {
            kind: DbValueKind::Other,
            bool_value: false,
            int_value: 0,
            text: format!("\\x{hex}"),
            length: i64::try_from(cell_len).unwrap_or(i64::MAX),
            truncated: false,
        }))
    }
}

async fn read_export_data_row<S: AsyncRead + Unpin>(stream: &mut S, body_len: usize, col_oids: &[u32]) -> Result<RowRead, WireErr> {
    let mut scratch = vec![0u8; STREAM_CHUNK_BYTES];
    if body_len > MAX_EXPORT_ROW_FRAME_BYTES {
        drain_bytes(stream, body_len, &mut scratch).await?;
        return Ok(RowRead::RowTooLarge);
    }
    if body_len < 2 {
        return Err(bad_proto());
    }
    let mut count_buf = [0u8; 2];
    stream.read_exact(&mut count_buf).await.map_err(|_| bad_proto())?;
    let mut remaining = body_len - 2;
    let col_count_i16 = i16::from_be_bytes(count_buf);
    if col_count_i16 < 0 {
        return Err(bad_proto());
    }
    let col_count = usize::try_from(col_count_i16).map_err(|_| bad_proto())?;
    let mut cells = Vec::with_capacity(col_count.min(256));
    let mut too_large = false;

    for idx in 0..col_count {
        if remaining < 4 {
            return Err(bad_proto());
        }
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).await.map_err(|_| bad_proto())?;
        remaining -= 4;
        let cell_len_i32 = i32::from_be_bytes(len_buf);
        if cell_len_i32 == -1 {
            if !too_large {
                cells.push(DbValue::null());
            }
            continue;
        }
        if cell_len_i32 < -1 {
            return Err(bad_proto());
        }
        let cell_len = usize::try_from(cell_len_i32).map_err(|_| bad_proto())?;
        if cell_len > remaining {
            return Err(bad_proto());
        }
        remaining -= cell_len;
        if too_large {
            drain_bytes(stream, cell_len, &mut scratch).await?;
            continue;
        }
        let oid = col_oids.get(idx).copied().unwrap_or(0);
        let decoded = if oid == BYTEA_OID {
            read_export_bytea(stream, cell_len, &mut scratch).await?
        } else if cell_len > MAX_EXPORT_CELL_BYTES {
            drain_bytes(stream, cell_len, &mut scratch).await?;
            None
        } else {
            let raw = read_full_bytes(stream, cell_len, &mut scratch).await?.unwrap_or_default();
            decode_text_cell(oid, raw)
        };
        match decoded {
            Some(val) => cells.push(val),
            None => {
                too_large = true;
                cells.clear();
            }
        }
    }
    if remaining != 0 {
        return Err(bad_proto());
    }
    Ok(if too_large { RowRead::CellTooLarge } else { RowRead::Row(cells) })
}

enum ExportFrame {
    Message(Message, Vec<u8>),
    DataRow(RowRead),
    CopyData,
    CopyBothResponse,
}

async fn read_export_frame_inner<S: AsyncRead + Unpin>(
    stream: &mut S,
    col_oids: &[u32],
    buf: &mut BytesMut,
) -> Result<ExportFrame, WireErr> {
    let mut header = [0u8; 5];
    stream.read_exact(&mut header).await.map_err(|_| bad_proto())?;
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len < 4 {
        return Err(bad_proto());
    }
    let body_len = len - 4;
    match header[0] {
        b'D' => read_export_data_row(stream, body_len, col_oids).await.map(ExportFrame::DataRow),
        b'd' => {
            let mut scratch = vec![0u8; STREAM_CHUNK_BYTES];
            drain_bytes(stream, body_len, &mut scratch).await?;
            Ok(ExportFrame::CopyData)
        }
        b'W' => {
            if len > MAX_PG_MESSAGE_BYTES {
                return Err(bad_proto());
            }
            let mut scratch = vec![0u8; STREAM_CHUNK_BYTES];
            drain_bytes(stream, body_len, &mut scratch).await?;
            Ok(ExportFrame::CopyBothResponse)
        }
        _ => {
            if len > MAX_PG_MESSAGE_BYTES {
                return Err(bad_proto());
            }
            let (msg, raw) = read_message_body(stream, header, body_len, buf, TestStep::Query).await?;
            Ok(ExportFrame::Message(msg, raw))
        }
    }
}

impl PgRowReader {
    /// Reads the next full row for an export without the 64 KiB cell preview truncation.
    pub(crate) async fn next_export_row(
        &mut self,
        stream: &mut DbStream,
        state: &mut PgSessionState,
        password: &[u8],
    ) -> Result<NextExportRow, WireErr> {
        if self.done {
            return Ok(NextExportRow::End);
        }
        loop {
            let frame = match stream {
                DbStream::Plain(s) => read_export_frame_inner(s, &self.col_oids, &mut self.buf).await?,
                DbStream::Tls(s) => read_export_frame_inner(s.as_mut(), &self.col_oids, &mut self.buf).await?,
            };
            match frame {
                ExportFrame::DataRow(RowRead::Row(cells)) => return Ok(NextExportRow::Row(cells)),
                ExportFrame::DataRow(RowRead::CellTooLarge) => return Ok(NextExportRow::CellTooLarge),
                ExportFrame::DataRow(RowRead::RowTooLarge) => return Ok(NextExportRow::RowTooLarge),
                ExportFrame::CopyData => {
                    if !self.copy_out_active && !self.copy_refused {
                        return Err(bad_proto());
                    }
                }
                ExportFrame::CopyBothResponse => {
                    self.refuse_copy_in(stream, "COPY BOTH is not supported").await?;
                }
                ExportFrame::Message(msg, raw) => match msg {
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
                        return Ok(NextExportRow::End);
                    }
                    _ => return Err(bad_proto()),
                },
            }
        }
    }
}
