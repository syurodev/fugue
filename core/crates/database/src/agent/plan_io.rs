//! Bounded reader for host-written `EXPLAIN (VERBOSE, FORMAT JSON)` output.
//!
//! Reads extended-protocol `DataRow` frames directly without the 64 KiB ordinary cell cap so
//! plans for wide partitioned tables (up to 256 partitions) remain inspectable within `max_bytes`.

use fugue_platform::errcode::Code;
use postgres_protocol::message::frontend;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio_util::bytes::BytesMut;

use super::read::exec_simple_drain;
use crate::pg::query::StatementError;
use crate::pg::wire::parse_error_fields;
use crate::pg::PgSessionState;
use crate::scrub::scrub;
use crate::transport::DbStream;

const DRAIN_CHUNK: usize = 8 * 1024;
const MAX_NON_DATA_FRAME: usize = 1024 * 1024;

pub(super) enum ExplainJson {
    Ok(String),
    TooLarge,
    Unavailable,
}

async fn drain_n<S: AsyncRead + Unpin>(stream: &mut S, mut left: usize) -> std::io::Result<()> {
    let mut scratch = [0u8; DRAIN_CHUNK];
    while left > 0 {
        let take = left.min(scratch.len());
        stream.read_exact(&mut scratch[..take]).await?;
        left -= take;
    }
    Ok(())
}

async fn read_col0_body<S: AsyncRead + Unpin>(stream: &mut S, body_len: usize, remaining: usize) -> std::io::Result<Option<Vec<u8>>> {
    if body_len > remaining || body_len < 6 {
        drain_n(stream, body_len).await?;
        return Ok(if body_len > remaining { None } else { Some(Vec::new()) });
    }
    let mut body = vec![0u8; body_len];
    stream.read_exact(&mut body).await?;
    let cols = i16::from_be_bytes([body[0], body[1]]);
    if cols <= 0 {
        return Ok(Some(Vec::new()));
    }
    let cell_len = i32::from_be_bytes([body[2], body[3], body[4], body[5]]);
    if cell_len < 0 {
        return Ok(Some(Vec::new()));
    }
    let end = 6usize.saturating_add(usize::try_from(cell_len).unwrap_or(usize::MAX));
    Ok(body.get(6..end).map(<[u8]>::to_vec))
}

async fn read_frames<S: AsyncRead + Unpin>(
    stream: &mut S,
    state: &mut PgSessionState,
    password: &[u8],
    max_bytes: usize,
) -> (String, bool, Option<StatementError>, bool) {
    let mut json = String::new();
    let mut oversized = false;
    let mut err: Option<StatementError> = None;
    let mut io_failed = false;
    let mut hdr = [0u8; 5];
    loop {
        if stream.read_exact(&mut hdr).await.is_err() {
            io_failed = true;
            break;
        }
        let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        if len < 4 {
            io_failed = true;
            break;
        }
        let body_len = len - 4;
        match hdr[0] {
            b'D' => {
                if oversized {
                    if drain_n(stream, body_len).await.is_err() {
                        io_failed = true;
                        break;
                    }
                    continue;
                }
                let rem = max_bytes.saturating_sub(json.len());
                match read_col0_body(stream, body_len, rem.saturating_add(6)).await {
                    Ok(Some(bytes)) => match std::str::from_utf8(&bytes) {
                        Ok(s) if json.len().saturating_add(s.len()) <= max_bytes => json.push_str(s),
                        Ok(_) => oversized = true,
                        Err(_) => {
                            io_failed = true;
                            oversized = false;
                            json.clear();
                        }
                    },
                    Ok(None) => oversized = true,
                    Err(_) => {
                        io_failed = true;
                        break;
                    }
                }
            }
            b'E' if body_len <= MAX_NON_DATA_FRAME => {
                let mut body = vec![0u8; body_len];
                if stream.read_exact(&mut body).await.is_err() {
                    io_failed = true;
                    break;
                }
                if err.is_none() {
                    let fields = parse_error_fields(&body);
                    let code = if fields.sqlstate == "57014" { Code::Canceled } else { Code::DatabaseQueryFailed };
                    err = Some(StatementError {
                        error_code: code,
                        sql_state: fields.sqlstate,
                        message: scrub(&fields.message, password),
                        message_truncated: false,
                        position: fields.position,
                    });
                }
            }
            b'Z' if body_len == 1 => {
                let mut st = [0u8; 1];
                if stream.read_exact(&mut st).await.is_err() {
                    io_failed = true;
                } else {
                    state.tx_status = st[0];
                }
                break;
            }
            _ => {
                if body_len > MAX_NON_DATA_FRAME || drain_n(stream, body_len).await.is_err() {
                    io_failed = true;
                    break;
                }
            }
        }
    }
    (json, oversized, err, io_failed)
}

/// Runs `EXPLAIN (VERBOSE, FORMAT JSON) <sql>` inside a savepoint and retains up to `max_bytes`.
pub(super) async fn run_explain_json(
    stream: &mut DbStream,
    state: &mut PgSessionState,
    sql: &str,
    password: &[u8],
    max_bytes: usize,
) -> Result<ExplainJson, StatementError> {
    if exec_simple_drain(stream, state, "SAVEPOINT _fugue_plan").await.is_err() {
        return Ok(ExplainJson::Unavailable);
    }
    let explain_sql = format!("EXPLAIN (VERBOSE, FORMAT JSON) {sql}");
    let mut out = BytesMut::new();
    let ok = frontend::parse("", &explain_sql, std::iter::empty::<u32>(), &mut out).is_ok()
        && frontend::bind("", "", std::iter::empty::<i16>(), std::iter::empty::<&[u8]>(), |_, _| unreachable!(), [0i16], &mut out).is_ok()
        && frontend::execute("", 0, &mut out).is_ok();
    if !ok {
        let _ = exec_simple_drain(stream, state, "RELEASE SAVEPOINT _fugue_plan").await;
        return Ok(ExplainJson::Unavailable);
    }
    frontend::sync(&mut out);
    if stream.write_all_flush(&out).await.is_err() {
        return Ok(ExplainJson::Unavailable);
    }
    let (json, oversized, err, io_failed) = match stream {
        DbStream::Plain(s) => read_frames(s, state, password, max_bytes).await,
        DbStream::Tls(s) => read_frames(s.as_mut(), state, password, max_bytes).await,
    };
    let sp_cmd = if state.tx_status == b'E' {
        "ROLLBACK TO SAVEPOINT _fugue_plan; RELEASE SAVEPOINT _fugue_plan"
    } else {
        "RELEASE SAVEPOINT _fugue_plan"
    };
    if !io_failed {
        let _ = exec_simple_drain(stream, state, sp_cmd).await;
    }
    if let Some(e) = err {
        if e.sql_state == "57014" {
            return Err(e);
        }
        return Ok(ExplainJson::Unavailable);
    }
    if oversized {
        return Ok(ExplainJson::TooLarge);
    }
    if io_failed || json.is_empty() {
        return Ok(ExplainJson::Unavailable);
    }
    Ok(ExplainJson::Ok(json))
}
