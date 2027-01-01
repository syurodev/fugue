//! Bounded PostgreSQL v3 frame reader, message parsers, and error response classification.

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::bytes::BytesMut;

use crate::scrub::{clean_name, clean_notice_checked, scrub};
use crate::testconn::TestStep;
use crate::transport::WireErr;

/// Maximum PostgreSQL protocol message length accepted from a server (1 MiB).
/// Streaming `DataRow` and `CopyData` bypass this cap in `pg::stream`.
pub(crate) const MAX_PG_MESSAGE_BYTES: usize = 1024 * 1024;

/// Parsed column metadata from a `RowDescription` message.
pub(crate) struct PgFieldDesc {
    pub(crate) name: String,
    pub(crate) table_oid: u32,
    pub(crate) attr_num: i16,
    pub(crate) type_oid: u32,
}

/// Parsed fields of a PostgreSQL `ErrorResponse` message.
pub(crate) struct PgErrorFields {
    pub(crate) sqlstate: String,
    pub(crate) message: String,
    pub(crate) position: u32,
}

/// Reads one PostgreSQL backend message with its length bounded to [`MAX_PG_MESSAGE_BYTES`]
/// before allocating memory for the body. Returns the parsed message and a copy of the body bytes
/// only for message types whose `postgres-protocol` iterators require `fallible-iterator 0.2`.
pub(crate) async fn read_message<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut BytesMut,
    step: TestStep,
) -> Result<(Message, Vec<u8>), WireErr> {
    let mut header = [0u8; 5];
    stream.read_exact(&mut header).await.map_err(|_| WireErr::new(step, Code::DatabaseUnreachable))?;
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if !(4..=MAX_PG_MESSAGE_BYTES).contains(&len) {
        return Err(WireErr::new(step, Code::DatabaseUnreachable));
    }
    read_message_body(stream, header, len - 4, buf, step).await
}

/// Reads the body of a message whose 5-byte header has already been read and validated.
pub(crate) async fn read_message_body<S: AsyncRead + Unpin>(
    stream: &mut S,
    header: [u8; 5],
    body_len: usize,
    buf: &mut BytesMut,
    step: TestStep,
) -> Result<(Message, Vec<u8>), WireErr> {
    buf.clear();
    buf.reserve(5 + body_len);
    buf.extend_from_slice(&header);
    buf.resize(5 + body_len, 0);
    if body_len > 0 {
        stream.read_exact(&mut buf[5..]).await.map_err(|_| WireErr::new(step, Code::DatabaseUnreachable))?;
    }
    let raw = if matches!(header[0], b'E' | b'R' | b'D' | b'N' | b'T') { buf[5..].to_vec() } else { Vec::new() };
    let parse_err = if step == TestStep::Auth { Code::DatabaseAuthFailed } else { Code::DatabaseUnreachable };
    match Message::parse(buf) {
        Ok(Some(msg)) => Ok((msg, raw)),
        Ok(None) | Err(_) => Err(WireErr::new(step, parse_err)),
    }
}

/// Parses null-terminated SASL mechanism names from an `AuthenticationSasl` body (after the 4-byte code).
pub(crate) fn parse_sasl_mechanisms(body: &[u8]) -> Vec<&str> {
    let mut rest = body.get(4..).unwrap_or(&[]);
    let mut out = Vec::new();
    while let Some(nul) = rest.iter().position(|&b| b == 0) {
        if nul == 0 {
            break;
        }
        if let Ok(name) = std::str::from_utf8(&rest[..nul]) {
            out.push(name);
        }
        rest = &rest[nul + 1..];
    }
    out
}

/// Parses the first column of a PostgreSQL `DataRow` body (text or raw bytes).
pub(crate) fn parse_first_column(body: &[u8]) -> Option<Vec<u8>> {
    if body.len() < 6 {
        return None;
    }
    let cols = i16::from_be_bytes([body[0], body[1]]);
    if cols <= 0 {
        return None;
    }
    let len = i32::from_be_bytes([body[2], body[3], body[4], body[5]]);
    if len < 0 {
        return None;
    }
    let len = usize::try_from(len).ok()?;
    let end = 6usize.checked_add(len)?;
    body.get(6..end).map(<[u8]>::to_vec)
}

/// Parses column names and data type OIDs from a `RowDescription` message body.
pub(crate) fn parse_row_description(body: &[u8]) -> Result<Vec<PgFieldDesc>, WireErr> {
    let bad = || WireErr::new(TestStep::Query, Code::DatabaseUnreachable);
    if body.len() < 2 {
        return Err(bad());
    }
    let count = i16::from_be_bytes([body[0], body[1]]);
    if count < 0 {
        return Err(bad());
    }
    let count = usize::try_from(count).map_err(|_| bad())?;
    let mut rest = &body[2..];
    let mut fields = Vec::with_capacity(count.min(256));
    for _ in 0..count {
        let nul = rest.iter().position(|&b| b == 0).ok_or_else(bad)?;
        let name = clean_name(&String::from_utf8_lossy(&rest[..nul]));
        rest = rest.get(nul + 1..).ok_or_else(bad)?;
        // Remaining fixed fields: table_oid(4) + attr_num(2) + type_oid(4) + type_size(2) + type_mod(4) + format(2) = 18 bytes.
        if rest.len() < 18 {
            return Err(bad());
        }
        let table_oid = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
        let attr_num = i16::from_be_bytes([rest[4], rest[5]]);
        let type_oid = u32::from_be_bytes([rest[6], rest[7], rest[8], rest[9]]);
        rest = &rest[18..];
        fields.push(PgFieldDesc { name, table_oid, attr_num, type_oid });
    }
    if !rest.is_empty() {
        return Err(bad());
    }
    Ok(fields)
}

/// Extracts `SQLSTATE`, `Message`, and 1-based `Position` from a PostgreSQL `ErrorResponse` body.
pub(crate) fn parse_error_fields(mut body: &[u8]) -> PgErrorFields {
    let mut sqlstate = String::new();
    let mut message = String::new();
    let mut position = 0u32;
    while let Some((&tag, rest)) = body.split_first() {
        if tag == 0 {
            break;
        }
        let Some(nul) = rest.iter().position(|&b| b == 0) else { break };
        let value = String::from_utf8_lossy(&rest[..nul]);
        match tag {
            b'C' => sqlstate = clean_name(&value),
            b'M' => message = value.into_owned(),
            b'P' => position = value.parse::<u32>().unwrap_or(0),
            _ => {}
        }
        body = &rest[nul + 1..];
    }
    PgErrorFields { sqlstate, message, position }
}

/// Extracts and cleans a PostgreSQL `NoticeResponse` message body (`"<severity>: <message>"`),
/// also reporting whether the notice was truncated by the 1 KiB cap.
pub(crate) fn parse_notice_checked(mut body: &[u8], password: &[u8]) -> (String, bool) {
    let mut severity = String::new();
    let mut message = String::new();
    while let Some((&tag, rest)) = body.split_first() {
        if tag == 0 {
            break;
        }
        let Some(nul) = rest.iter().position(|&b| b == 0) else { break };
        let value = String::from_utf8_lossy(&rest[..nul]);
        match tag {
            b'S' => severity = value.into_owned(),
            b'M' => message = value.into_owned(),
            _ => {}
        }
        body = &rest[nul + 1..];
    }
    let combined = if severity.is_empty() { message } else { format!("{severity}: {message}") };
    clean_notice_checked(&combined, password)
}

/// Parses rows affected from a `CommandComplete` tag (matching Go `pg_conn.go`).
pub(crate) fn parse_command_tag_rows_affected(tag: &str) -> Option<i64> {
    let mut parts = tag.split_ascii_whitespace();
    let verb = parts.next()?;
    let count_str = match verb {
        "INSERT" => {
            let _oid = parts.next()?;
            parts.next()?
        }
        "UPDATE" | "DELETE" | "SELECT" => parts.next()?,
        _ => return None,
    };
    count_str.parse::<i64>().ok()
}

/// Classifies a PostgreSQL `ErrorResponse` body into a step, stable code, and scrubbed server message.
pub(crate) fn classify_error_response(body: &[u8], default_step: TestStep, password: &[u8]) -> WireErr {
    let fields = parse_error_fields(body);
    let scrubbed = scrub(&fields.message, password);
    let connecting = default_step != TestStep::Query;
    if fields.sqlstate == "3D000" {
        let step = if connecting { TestStep::Database } else { TestStep::Query };
        return WireErr::with_server_message(step, Code::DatabaseDBNotFound, scrubbed);
    }
    if fields.sqlstate.starts_with("28") {
        let step = if connecting { TestStep::Auth } else { TestStep::Query };
        return WireErr::with_server_message(step, Code::DatabaseAuthFailed, scrubbed);
    }
    let code = if default_step == TestStep::Auth { Code::DatabaseAuthFailed } else { Code::DatabaseUnreachable };
    WireErr::with_server_message(default_step, code, scrubbed)
}
