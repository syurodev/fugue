//! Bounded PostgreSQL v3 frame reader and error response classification.

use fugue_platform::errcode::Code;
use postgres_protocol::message::backend::Message;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::bytes::BytesMut;

use crate::scrub::scrub;
use crate::testconn::TestStep;

/// Maximum PostgreSQL protocol message length accepted from a server (1 MiB).
pub(crate) const MAX_PG_MESSAGE_BYTES: usize = 1024 * 1024;

/// A failure from the PostgreSQL wire loop. Never holds a password, DSN, host or user.
#[derive(Debug)]
pub(crate) struct PgErr {
    pub(crate) step: TestStep,
    pub(crate) code: Code,
    /// Already scrubbed server error message, if the server sent an `ErrorResponse`.
    pub(crate) server_message: String,
}

impl PgErr {
    pub(crate) fn new(step: TestStep, code: Code) -> Self {
        Self { step, code, server_message: String::new() }
    }

    pub(crate) fn with_server_message(step: TestStep, code: Code, server_message: String) -> Self {
        Self { step, code, server_message }
    }
}

/// Reads one PostgreSQL backend message with its length bounded to [`MAX_PG_MESSAGE_BYTES`]
/// before allocating memory for the body. Returns the parsed message and a copy of the body bytes
/// only for message types whose `postgres-protocol` iterators require `fallible-iterator 0.2`.
pub(crate) async fn read_message<S: AsyncRead + Unpin>(
    stream: &mut S,
    buf: &mut BytesMut,
    step: TestStep,
) -> Result<(Message, Vec<u8>), PgErr> {
    let mut header = [0u8; 5];
    stream.read_exact(&mut header).await.map_err(|_| PgErr::new(step, Code::DatabaseUnreachable))?;
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    if !(4..=MAX_PG_MESSAGE_BYTES).contains(&len) {
        return Err(PgErr::new(step, Code::DatabaseUnreachable));
    }
    let body_len = len - 4;
    buf.clear();
    buf.reserve(5 + body_len);
    buf.extend_from_slice(&header);
    buf.resize(5 + body_len, 0);
    if body_len > 0 {
        stream.read_exact(&mut buf[5..]).await.map_err(|_| PgErr::new(step, Code::DatabaseUnreachable))?;
    }
    let raw = if matches!(header[0], b'E' | b'R' | b'D') { buf[5..].to_vec() } else { Vec::new() };
    let parse_err = if step == TestStep::Auth { Code::DatabaseAuthFailed } else { Code::DatabaseUnreachable };
    match Message::parse(buf) {
        Ok(Some(msg)) => Ok((msg, raw)),
        Ok(None) | Err(_) => Err(PgErr::new(step, parse_err)),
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

/// Classifies a PostgreSQL `ErrorResponse` body into a step, stable code, and scrubbed server message.
pub(crate) fn classify_error_response(mut body: &[u8], default_step: TestStep, password: &[u8]) -> PgErr {
    let mut sqlstate = String::new();
    let mut message = String::new();
    while let Some((&tag, rest)) = body.split_first() {
        if tag == 0 {
            break;
        }
        let Some(nul) = rest.iter().position(|&b| b == 0) else { break };
        let value = String::from_utf8_lossy(&rest[..nul]);
        match tag {
            b'C' => sqlstate = value.into_owned(),
            b'M' => message = value.into_owned(),
            _ => {}
        }
        body = &rest[nul + 1..];
    }
    let scrubbed = scrub(&message, password);
    if sqlstate == "3D000" {
        return PgErr::with_server_message(TestStep::Database, Code::DatabaseDBNotFound, scrubbed);
    }
    if sqlstate.starts_with("28") {
        return PgErr::with_server_message(TestStep::Auth, Code::DatabaseAuthFailed, scrubbed);
    }
    let code = if default_step == TestStep::Auth { Code::DatabaseAuthFailed } else { Code::DatabaseUnreachable };
    PgErr::with_server_message(default_step, code, scrubbed)
}
