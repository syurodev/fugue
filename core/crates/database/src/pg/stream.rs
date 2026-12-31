//! Streaming PostgreSQL v3 frame reader for query execution.
//!
//! `DataRow` (`'D'`) and `CopyData` (`'d'`) bypass the 1 MiB message cap and are read in 8 KiB
//! chunks so a 16 MiB cell neither fails nor is buffered whole (Rule 10). Every other message
//! keeps the 1 MiB cap before body allocation.

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::bytes::BytesMut;

use crate::pg::value::{encode_cell, hex_nibble, text_value, DbValue, DbValueKind, BINARY_PREVIEW_BYTES, MAX_CELL_BYTES};
use crate::pg::wire::{read_message_body, MAX_PG_MESSAGE_BYTES};
use crate::testconn::TestStep;
use crate::transport::{DbStream, WireErr};

const STREAM_CHUNK_BYTES: usize = 8 * 1024;
/// Slightly above 64 KiB so a multi-byte UTF-8 boundary can be seen cleanly when cutting.
const TEXT_PREFIX_CAP: usize = MAX_CELL_BYTES + 4;
const BYTEA_OID: u32 = 17;

pub(crate) enum QueryFrame {
    Message(Message, Vec<u8>),
    /// `Some(cells)` when retained within `max_row_bytes`, `None` when drained/discarded.
    DataRow(Option<Vec<DbValue>>),
    CopyData,
    CopyBothResponse,
}

fn bad_proto() -> WireErr {
    WireErr::new(TestStep::Query, Code::DatabaseUnreachable)
}

/// Reads one PostgreSQL frame during extended query execution.
/// When `max_row_bytes` is `None`, `DataRow` payloads are drained without allocating cell values.
pub(crate) async fn read_query_frame(
    stream: &mut DbStream,
    col_oids: &[u32],
    buf: &mut BytesMut,
    max_row_bytes: Option<usize>,
) -> Result<QueryFrame, WireErr> {
    match stream {
        DbStream::Plain(s) => read_query_frame_inner(s, col_oids, buf, max_row_bytes).await,
        DbStream::Tls(s) => read_query_frame_inner(s.as_mut(), col_oids, buf, max_row_bytes).await,
    }
}

async fn read_query_frame_inner<S: AsyncRead + Unpin>(
    stream: &mut S,
    col_oids: &[u32],
    buf: &mut BytesMut,
    max_row_bytes: Option<usize>,
) -> Result<QueryFrame, WireErr> {
    let mut header = [0u8; 5];
    stream.read_exact(&mut header).await.map_err(|_| bad_proto())?;
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len < 4 {
        return Err(bad_proto());
    }
    let body_len = len - 4;
    match header[0] {
        b'D' => stream_data_row(stream, body_len, col_oids, max_row_bytes).await.map(QueryFrame::DataRow),
        b'd' => {
            drain_bytes(stream, body_len).await?;
            Ok(QueryFrame::CopyData)
        }
        b'W' => {
            if len > MAX_PG_MESSAGE_BYTES {
                return Err(bad_proto());
            }
            drain_bytes(stream, body_len).await?;
            Ok(QueryFrame::CopyBothResponse)
        }
        _ => {
            if len > MAX_PG_MESSAGE_BYTES {
                return Err(bad_proto());
            }
            let (msg, raw) = read_message_body(stream, header, body_len, buf, TestStep::Query).await?;
            Ok(QueryFrame::Message(msg, raw))
        }
    }
}

async fn drain_bytes<S: AsyncRead + Unpin>(stream: &mut S, remaining: usize) -> Result<(), WireErr> {
    let mut scratch = vec![0u8; STREAM_CHUNK_BYTES];
    drain_with_scratch(stream, remaining, &mut scratch).await
}

async fn drain_with_scratch<S: AsyncRead + Unpin>(stream: &mut S, mut remaining: usize, scratch: &mut [u8]) -> Result<(), WireErr> {
    while remaining > 0 {
        let take = remaining.min(scratch.len());
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        remaining -= take;
    }
    Ok(())
}

async fn stream_data_row<S: AsyncRead + Unpin>(
    stream: &mut S,
    body_len: usize,
    col_oids: &[u32],
    max_row_bytes: Option<usize>,
) -> Result<Option<Vec<DbValue>>, WireErr> {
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
    let mut retaining = max_row_bytes.is_some();
    let budget = max_row_bytes.unwrap_or(0);
    let mut retained_bytes = 16usize;
    if retaining && retained_bytes > budget {
        retaining = false;
    }
    let mut cells = if retaining { Vec::with_capacity(col_count.min(256)) } else { Vec::new() };
    // Heap buffer keeps the future state machine small across awaits.
    let mut scratch = vec![0u8; STREAM_CHUNK_BYTES];

    for idx in 0..col_count {
        if remaining < 4 {
            return Err(bad_proto());
        }
        let mut len_buf = [0u8; 4];
        stream.read_exact(&mut len_buf).await.map_err(|_| bad_proto())?;
        remaining -= 4;
        let cell_len_i32 = i32::from_be_bytes(len_buf);
        if cell_len_i32 == -1 {
            if retaining {
                let cell = DbValue::null();
                retained_bytes = retained_bytes.saturating_add(cell.est_bytes());
                if retained_bytes > budget {
                    retaining = false;
                    cells.clear();
                } else {
                    cells.push(cell);
                }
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
        if !retaining {
            drain_with_scratch(stream, cell_len, &mut scratch).await?;
            continue;
        }
        let oid = col_oids.get(idx).copied().unwrap_or(0);
        let cell = if oid == BYTEA_OID {
            stream_bytea_cell(stream, cell_len, &mut scratch).await?
        } else {
            stream_text_cell(stream, oid, cell_len, &mut scratch).await?
        };
        retained_bytes = retained_bytes.saturating_add(cell.est_bytes());
        if retained_bytes > budget {
            retaining = false;
            cells.clear();
        } else {
            cells.push(cell);
        }
    }
    if remaining != 0 {
        return Err(bad_proto());
    }
    Ok(retaining.then_some(cells))
}

async fn stream_text_cell<S: AsyncRead + Unpin>(stream: &mut S, oid: u32, cell_len: usize, scratch: &mut [u8]) -> Result<DbValue, WireErr> {
    let keep = cell_len.min(TEXT_PREFIX_CAP);
    let mut prefix = Vec::with_capacity(keep);
    let mut remaining = cell_len;
    while remaining > 0 {
        let take = remaining.min(STREAM_CHUNK_BYTES);
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        if prefix.len() < keep {
            let add = (keep - prefix.len()).min(take);
            prefix.extend_from_slice(&scratch[..add]);
        }
        remaining -= take;
    }
    Ok(encode_cell(oid, &prefix, cell_len))
}

async fn stream_bytea_cell<S: AsyncRead + Unpin>(stream: &mut S, cell_len: usize, scratch: &mut [u8]) -> Result<DbValue, WireErr> {
    if cell_len < 2 || !(cell_len - 2).is_multiple_of(2) {
        return stream_text_cell(stream, 0, cell_len, scratch).await;
    }
    let mut lead = [0u8; 2];
    stream.read_exact(&mut lead).await.map_err(|_| bad_proto())?;
    let mut remaining = cell_len - 2;
    let keep = cell_len.min(TEXT_PREFIX_CAP);
    let mut raw_prefix = Vec::with_capacity(keep.min(128));
    raw_prefix.extend_from_slice(&lead);
    if lead != *b"\\x" {
        while remaining > 0 {
            let take = remaining.min(STREAM_CHUNK_BYTES);
            stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
            if raw_prefix.len() < keep {
                let add = (keep - raw_prefix.len()).min(take);
                raw_prefix.extend_from_slice(&scratch[..add]);
            }
            remaining -= take;
        }
        return Ok(text_value(DbValueKind::Other, &raw_prefix, cell_len));
    }

    let decoded_len = remaining / 2;
    let mut preview = Vec::with_capacity(decoded_len.min(BINARY_PREVIEW_BYTES));
    let mut valid_hex = true;
    let mut pending_hi: Option<u8> = None;

    while remaining > 0 {
        let take = remaining.min(STREAM_CHUNK_BYTES);
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        if valid_hex {
            for &b in &scratch[..take] {
                let Some(nibble) = hex_nibble(b) else {
                    valid_hex = false;
                    break;
                };
                match pending_hi.take() {
                    None => pending_hi = Some(nibble),
                    Some(hi) if preview.len() < BINARY_PREVIEW_BYTES => preview.push((hi << 4) | nibble),
                    Some(_) => {}
                }
            }
        }
        if raw_prefix.len() < keep {
            // Retain prefix only up to TEXT_PREFIX_CAP in case a later byte is invalid hex.
            let add = (keep - raw_prefix.len()).min(take);
            raw_prefix.extend_from_slice(&scratch[..add]);
        }
        remaining -= take;
    }

    if valid_hex && pending_hi.is_none() {
        Ok(DbValue::binary(&preview, decoded_len))
    } else {
        Ok(text_value(DbValueKind::Other, &raw_prefix, cell_len))
    }
}
