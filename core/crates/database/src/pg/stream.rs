//! Streaming PostgreSQL v3 frame reader for query execution.
//!
//! `DataRow` (`'D'`) and `CopyData` (`'d'`) bypass the 1 MiB message cap and are read in 8 KiB
//! chunks so a 16 MiB cell neither fails nor is buffered whole (Rule 10). Truncated cell bytes are
//! retained incrementally against [`CellBudget`] without allocating from declared lengths (Rule 7).

use std::sync::{Arc, Mutex, PoisonError};

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::bytes::BytesMut;

use crate::pg::value::{encode_cell, hex_nibble, text_value, DbValue, DbValueKind, BINARY_PREVIEW_BYTES, MAX_CELL_BYTES};
use crate::pg::wire::{read_message_body, MAX_PG_MESSAGE_BYTES};
use crate::session::cells::{CellStore, RetainedCell, SessionQuota, MAX_FETCH_CELL_BYTES};
use crate::testconn::TestStep;
use crate::transport::{DbStream, WireErr};

const STREAM_CHUNK_BYTES: usize = 8 * 1024;
/// Slightly above 64 KiB so a multi-byte UTF-8 boundary can be seen cleanly when cutting.
const TEXT_PREFIX_CAP: usize = MAX_CELL_BYTES + 4;
const BYTEA_OID: u32 = 17;

/// One decoded row plus any truncated cells retained for `FetchCell`.
pub(crate) struct StreamedRow {
    pub(crate) cells: Vec<DbValue>,
    pub(crate) retained: Vec<(usize, RetainedCell)>,
}

impl StreamedRow {
    pub(crate) fn est_bytes(&self) -> usize {
        self.cells.iter().map(DbValue::est_bytes).sum::<usize>() + 16
    }
}

pub(crate) enum QueryFrame {
    Message(Message, Vec<u8>),
    /// `Some(row)` when retained within `max_row_bytes`, `None` when drained/discarded.
    DataRow(Option<StreamedRow>),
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
    cell_store: Option<&Arc<Mutex<CellStore>>>,
) -> Result<QueryFrame, WireErr> {
    match stream {
        DbStream::Plain(s) => read_query_frame_inner(s, col_oids, buf, max_row_bytes, cell_store).await,
        DbStream::Tls(s) => read_query_frame_inner(s.as_mut(), col_oids, buf, max_row_bytes, cell_store).await,
    }
}

async fn read_query_frame_inner<S: AsyncRead + Unpin>(
    stream: &mut S,
    col_oids: &[u32],
    buf: &mut BytesMut,
    max_row_bytes: Option<usize>,
    cell_store: Option<&Arc<Mutex<CellStore>>>,
) -> Result<QueryFrame, WireErr> {
    let mut header = [0u8; 5];
    stream.read_exact(&mut header).await.map_err(|_| bad_proto())?;
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if len < 4 {
        return Err(bad_proto());
    }
    let body_len = len - 4;
    match header[0] {
        b'D' => stream_data_row(stream, body_len, col_oids, max_row_bytes, cell_store).await.map(QueryFrame::DataRow),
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

struct RetentionBuf {
    store: Arc<Mutex<CellStore>>,
    quota: Arc<SessionQuota>,
    data: Vec<u8>,
    reserved: usize,
    active: bool,
}

impl RetentionBuf {
    fn new(store: &Arc<Mutex<CellStore>>) -> Self {
        let quota = store.lock().unwrap_or_else(PoisonError::into_inner).quota();
        Self { store: Arc::clone(store), quota, data: Vec::new(), reserved: 0, active: true }
    }

    fn append(&mut self, bytes: &[u8]) {
        if !self.active || bytes.is_empty() {
            return;
        }
        let room = MAX_FETCH_CELL_BYTES.saturating_sub(self.data.len());
        let take = bytes.len().min(room);
        if take == 0 {
            return;
        }
        if self.store.lock().unwrap_or_else(PoisonError::into_inner).reserve_bytes(take) {
            self.reserved += take;
            self.data.extend_from_slice(&bytes[..take]);
        } else {
            self.abandon();
        }
    }

    fn abandon(&mut self) {
        self.quota.release(self.reserved);
        self.reserved = 0;
        self.data = Vec::new();
        self.active = false;
    }

    fn finish(mut self, kind: DbValueKind, length: i64) -> Option<RetainedCell> {
        if !self.active || self.data.is_empty() {
            return None;
        }
        let data = std::mem::take(&mut self.data);
        let reserved = self.reserved;
        self.reserved = 0;
        let truncated = i64::try_from(data.len()).unwrap_or(i64::MAX) < length;
        Some(RetainedCell::new(kind, data, length, truncated, reserved, Arc::clone(&self.quota)))
    }
}

impl Drop for RetentionBuf {
    fn drop(&mut self) {
        if self.reserved > 0 {
            self.quota.release(self.reserved);
        }
    }
}

async fn stream_data_row<S: AsyncRead + Unpin>(
    stream: &mut S,
    body_len: usize,
    col_oids: &[u32],
    max_row_bytes: Option<usize>,
    cell_store: Option<&Arc<Mutex<CellStore>>>,
) -> Result<Option<StreamedRow>, WireErr> {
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
    let budget = max_row_bytes.unwrap_or(0);
    let mut retained_bytes = 16usize;
    let mut retaining = max_row_bytes.is_some() && retained_bytes <= budget;
    let mut cells = if retaining { Vec::with_capacity(col_count.min(256)) } else { Vec::new() };
    let mut retained = Vec::new();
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
                    retained.clear();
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
        let (cell, full) = if oid == BYTEA_OID {
            stream_bytea_cell(stream, cell_len, &mut scratch, cell_store).await?
        } else {
            stream_text_cell(stream, oid, cell_len, &mut scratch, cell_store).await?
        };
        retained_bytes = retained_bytes.saturating_add(cell.est_bytes());
        if retained_bytes > budget {
            retaining = false;
            cells.clear();
            retained.clear();
        } else {
            cells.push(cell);
            if let Some(rc) = full {
                retained.push((idx, rc));
            }
        }
    }
    if remaining != 0 {
        return Err(bad_proto());
    }
    Ok(retaining.then_some(StreamedRow { cells, retained }))
}

async fn stream_text_cell<S: AsyncRead + Unpin>(
    stream: &mut S,
    oid: u32,
    cell_len: usize,
    scratch: &mut [u8],
    cell_store: Option<&Arc<Mutex<CellStore>>>,
) -> Result<(DbValue, Option<RetainedCell>), WireErr> {
    let keep = cell_len.min(TEXT_PREFIX_CAP);
    let mut prefix = Vec::with_capacity(keep);
    let mut rbuf = if cell_len > MAX_CELL_BYTES { cell_store.map(RetentionBuf::new) } else { None };
    let mut remaining = cell_len;
    while remaining > 0 {
        let take = remaining.min(STREAM_CHUNK_BYTES);
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        if prefix.len() < keep {
            let add = (keep - prefix.len()).min(take);
            prefix.extend_from_slice(&scratch[..add]);
        }
        if let Some(rb) = rbuf.as_mut() {
            rb.append(&scratch[..take]);
        }
        remaining -= take;
    }
    let val = encode_cell(oid, &prefix, cell_len);
    let full = if val.truncated {
        match rbuf {
            Some(rb) => rb.finish(val.kind, val.length),
            None => cell_store.and_then(|s| {
                let mut rb = RetentionBuf::new(s);
                rb.append(&prefix);
                rb.finish(val.kind, val.length)
            }),
        }
    } else {
        None
    };
    Ok((val, full))
}

async fn stream_bytea_cell<S: AsyncRead + Unpin>(
    stream: &mut S,
    cell_len: usize,
    scratch: &mut [u8],
    cell_store: Option<&Arc<Mutex<CellStore>>>,
) -> Result<(DbValue, Option<RetainedCell>), WireErr> {
    if cell_len < 2 || !(cell_len - 2).is_multiple_of(2) {
        return stream_text_cell(stream, 0, cell_len, scratch, cell_store).await;
    }
    let mut lead = [0u8; 2];
    stream.read_exact(&mut lead).await.map_err(|_| bad_proto())?;
    let mut remaining = cell_len - 2;
    let keep = cell_len.min(TEXT_PREFIX_CAP);
    let mut raw_prefix = Vec::with_capacity(keep.min(128));
    raw_prefix.extend_from_slice(&lead);
    if lead != *b"\\x" {
        let mut rbuf = if cell_len > MAX_CELL_BYTES { cell_store.map(RetentionBuf::new) } else { None };
        if let Some(rb) = rbuf.as_mut() {
            rb.append(&lead);
        }
        while remaining > 0 {
            let take = remaining.min(STREAM_CHUNK_BYTES);
            stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
            if raw_prefix.len() < keep {
                let add = (keep - raw_prefix.len()).min(take);
                raw_prefix.extend_from_slice(&scratch[..add]);
            }
            if let Some(rb) = rbuf.as_mut() {
                rb.append(&scratch[..take]);
            }
            remaining -= take;
        }
        let val = text_value(DbValueKind::Other, &raw_prefix, cell_len);
        let full = if val.truncated { rbuf.and_then(|rb| rb.finish(val.kind, val.length)) } else { None };
        return Ok((val, full));
    }

    let decoded_len = remaining / 2;
    let mut preview = Vec::with_capacity(decoded_len.min(BINARY_PREVIEW_BYTES));
    let mut rbuf = if decoded_len > BINARY_PREVIEW_BYTES { cell_store.map(RetentionBuf::new) } else { None };
    let mut decoded_chunk = if rbuf.is_some() { Vec::with_capacity(STREAM_CHUNK_BYTES / 2) } else { Vec::new() };
    let mut valid_hex = true;
    let mut pending_hi: Option<u8> = None;

    while remaining > 0 {
        let take = remaining.min(STREAM_CHUNK_BYTES);
        stream.read_exact(&mut scratch[..take]).await.map_err(|_| bad_proto())?;
        if valid_hex {
            decoded_chunk.clear();
            for &b in &scratch[..take] {
                let Some(nibble) = hex_nibble(b) else {
                    valid_hex = false;
                    if let Some(rb) = rbuf.as_mut() {
                        rb.abandon();
                    }
                    break;
                };
                match pending_hi.take() {
                    None => pending_hi = Some(nibble),
                    Some(hi) => {
                        let byte = (hi << 4) | nibble;
                        if preview.len() < BINARY_PREVIEW_BYTES {
                            preview.push(byte);
                        }
                        if rbuf.as_ref().is_some_and(|r| r.active && r.data.len() + decoded_chunk.len() < MAX_FETCH_CELL_BYTES) {
                            decoded_chunk.push(byte);
                        }
                    }
                }
            }
            if valid_hex {
                if let Some(rb) = rbuf.as_mut() {
                    rb.append(&decoded_chunk);
                }
            }
        }
        if raw_prefix.len() < keep {
            let add = (keep - raw_prefix.len()).min(take);
            raw_prefix.extend_from_slice(&scratch[..add]);
        }
        remaining -= take;
    }

    if valid_hex && pending_hi.is_none() {
        let val = DbValue::binary(&preview, decoded_len);
        let full = if val.truncated { rbuf.and_then(|rb| rb.finish(val.kind, val.length)) } else { None };
        Ok((val, full))
    } else {
        let val = text_value(DbValueKind::Other, &raw_prefix, cell_len);
        let full = if val.truncated {
            cell_store.and_then(|s| {
                let mut rb = RetentionBuf::new(s);
                rb.append(&raw_prefix);
                rb.finish(val.kind, val.length)
            })
        } else {
            None
        };
        Ok((val, full))
    }
}
