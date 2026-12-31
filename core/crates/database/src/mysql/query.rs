//! Simple text-protocol queries (`SELECT 1`, `SELECT VERSION()`) and `COM_QUIT`.

use fugue_platform::errcode::Code;

use crate::databases::{accept_database_name, ListErr, MAX_DATABASE_NAMES, MYSQL_LIST_DATABASES_SQL};
use crate::mysql::packet::{classify_err_packet, PacketIo};
use crate::scrub::clean_version;
use crate::testconn::TestStep;
use crate::transport::WireErr;

const COM_QUIT: u8 = 0x01;
const COM_QUERY: u8 = 0x03;

/// Runs `SELECT 1`, `SELECT VERSION()`, then sends `COM_QUIT`.
pub(crate) async fn ping_and_quit(io: &mut PacketIo, deprecate_eof: bool, password: &[u8]) -> Result<String, WireErr> {
    let one = query_first_col(io, deprecate_eof, "SELECT 1", password).await?;
    if one.as_deref() != Some(b"1") {
        return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable));
    }
    let version_bytes = query_first_col(io, deprecate_eof, "SELECT VERSION()", password).await?;
    let version_raw = version_bytes.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    io.reset_seq();
    let _ = io.write_packet(&[COM_QUIT], TestStep::Query).await;
    Ok(clean_version(&version_raw))
}

/// Lists databases (schemas) accessible to the user. Returns `(names, ready)` where `ready` is
/// `false` when the row cap was reached before EOF (caller must drop the connection).
pub(crate) async fn list_databases(io: &mut PacketIo, deprecate_eof: bool, password: &[u8]) -> Result<(Vec<String>, bool), ListErr> {
    io.reset_seq();
    let mut cmd = Vec::with_capacity(1 + MYSQL_LIST_DATABASES_SQL.len());
    cmd.push(COM_QUERY);
    cmd.extend_from_slice(MYSQL_LIST_DATABASES_SQL.as_bytes());
    io.write_packet(&cmd, TestStep::Query).await.map_err(ListErr::BeforeReply)?;

    let first = io.read_packet_tagged(TestStep::Query).await?;
    match first.first().copied() {
        Some(0xFF) => return Err(ListErr::AfterReply(classify_err_packet(&first, TestStep::Query, password))),
        // LOCAL INFILE request (0xFB): refuse immediately, open no file, send nothing.
        Some(0xFB) => return Err(ListErr::AfterReply(WireErr::new(TestStep::Query, Code::DatabaseUnreachable))),
        Some(0x00) => return Ok((Vec::new(), true)),
        Some(_) => {}
        None => return Err(ListErr::AfterReply(WireErr::new(TestStep::Query, Code::DatabaseUnreachable))),
    }
    let (col_count, _) =
        read_lenenc_int(&first).ok_or_else(|| ListErr::AfterReply(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)))?;
    if col_count == 0 {
        return Ok((Vec::new(), true));
    }
    for _ in 0..col_count {
        let pkt = io.read_packet(TestStep::Query).await.map_err(ListErr::AfterReply)?;
        if pkt.first() == Some(&0xFF) {
            return Err(ListErr::AfterReply(classify_err_packet(&pkt, TestStep::Query, password)));
        }
    }
    if !deprecate_eof {
        let eof = io.read_packet(TestStep::Query).await.map_err(ListErr::AfterReply)?;
        if eof.first() != Some(&0xFE) || eof.len() >= 9 {
            return Err(ListErr::AfterReply(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)));
        }
    }

    let mut names = Vec::new();
    let mut rows_seen = 0usize;
    loop {
        let row = io.read_packet(TestStep::Query).await.map_err(ListErr::AfterReply)?;
        match row.first().copied() {
            Some(0xFF) => return Err(ListErr::AfterReply(classify_err_packet(&row, TestStep::Query, password))),
            Some(0xFE) if deprecate_eof || row.len() < 9 => return Ok((names, true)),
            Some(_) => {
                rows_seen += 1;
                if let Some(bytes) = parse_first_text_col(&row).map_err(ListErr::AfterReply)? {
                    if let Some(name) = accept_database_name(&bytes) {
                        names.push(name);
                    }
                }
                if rows_seen >= MAX_DATABASE_NAMES {
                    // Stop without draining remaining rows; caller drops the connection.
                    return Ok((names, false));
                }
            }
            None => return Err(ListErr::AfterReply(WireErr::new(TestStep::Query, Code::DatabaseUnreachable))),
        }
    }
}

async fn query_first_col(io: &mut PacketIo, deprecate_eof: bool, sql: &str, password: &[u8]) -> Result<Option<Vec<u8>>, WireErr> {
    io.reset_seq();
    let mut cmd = Vec::with_capacity(1 + sql.len());
    cmd.push(COM_QUERY);
    cmd.extend_from_slice(sql.as_bytes());
    io.write_packet(&cmd, TestStep::Query).await?;

    let first = io.read_packet(TestStep::Query).await?;
    match first.first().copied() {
        Some(0xFF) => return Err(classify_err_packet(&first, TestStep::Query, password)),
        // LOCAL INFILE request (0xFB): refuse immediately, open no file, send nothing.
        Some(0xFB) => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
        Some(0x00) => return Ok(None),
        Some(_) => {}
        None => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
    }

    let (col_count, _) = read_lenenc_int(&first).ok_or_else(|| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
    if col_count == 0 {
        return Ok(None);
    }
    for _ in 0..col_count {
        let pkt = io.read_packet(TestStep::Query).await?;
        if pkt.first() == Some(&0xFF) {
            return Err(classify_err_packet(&pkt, TestStep::Query, password));
        }
    }
    if !deprecate_eof {
        let eof = io.read_packet(TestStep::Query).await?;
        if eof.first() != Some(&0xFE) || eof.len() >= 9 {
            return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable));
        }
    }

    let mut first_val: Option<Vec<u8>> = None;
    loop {
        let row = io.read_packet(TestStep::Query).await?;
        match row.first().copied() {
            Some(0xFF) => return Err(classify_err_packet(&row, TestStep::Query, password)),
            Some(0xFE) if deprecate_eof || row.len() < 9 => return Ok(first_val),
            Some(_) if first_val.is_none() => {
                first_val = parse_first_text_col(&row)?;
            }
            Some(_) => {}
            None => return Err(WireErr::new(TestStep::Query, Code::DatabaseUnreachable)),
        }
    }
}

fn read_lenenc_int(buf: &[u8]) -> Option<(usize, usize)> {
    let &first = buf.first()?;
    match first {
        0..=0xFA => Some((usize::from(first), 1)),
        0xFC => {
            let b = buf.get(1..3)?;
            Some((usize::from(u16::from_le_bytes([b[0], b[1]])), 3))
        }
        0xFD => {
            let b = buf.get(1..4)?;
            Some(((b[0] as usize) | ((b[1] as usize) << 8) | ((b[2] as usize) << 16), 4))
        }
        0xFE => {
            let b = buf.get(1..9)?;
            let val = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
            usize::try_from(val).ok().map(|v| (v, 9))
        }
        _ => None,
    }
}

fn parse_first_text_col(row: &[u8]) -> Result<Option<Vec<u8>>, WireErr> {
    if row.first() == Some(&0xFB) {
        return Ok(None);
    }
    let (len, hdr) = read_lenenc_int(row).ok_or_else(|| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
    let end = hdr.checked_add(len).ok_or_else(|| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
    let val = row.get(hdr..end).ok_or_else(|| WireErr::new(TestStep::Query, Code::DatabaseUnreachable))?;
    Ok(Some(val.to_vec()))
}
