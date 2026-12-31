//! Action execution helpers for `fake_pg_ext`.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtObserved};

pub(super) async fn write_frame<S: AsyncWrite + Unpin>(s: &mut S, tag: u8, body: &[u8]) -> std::io::Result<()> {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    s.write_all(&hdr).await?;
    s.write_all(body).await?;
    s.flush().await
}

pub(super) async fn send_param<S: AsyncWrite + Unpin>(s: &mut S, name: &str, value: &str) -> std::io::Result<()> {
    let mut body = Vec::with_capacity(name.len() + value.len() + 2);
    body.extend_from_slice(name.as_bytes());
    body.push(0);
    body.extend_from_slice(value.as_bytes());
    body.push(0);
    write_frame(s, b'S', &body).await
}

pub(super) async fn send_error<S: AsyncWrite + Unpin>(s: &mut S, sqlstate: &str, msg: &str, pos: u32) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.push(b'S');
    body.extend_from_slice(b"ERROR\0");
    body.push(b'C');
    body.extend_from_slice(sqlstate.as_bytes());
    body.push(0);
    body.push(b'M');
    body.extend_from_slice(msg.as_bytes());
    body.push(0);
    if pos > 0 {
        body.push(b'P');
        body.extend_from_slice(pos.to_string().as_bytes());
        body.push(0);
    }
    body.push(0);
    write_frame(s, b'E', &body).await
}

async fn send_notice<S: AsyncWrite + Unpin>(s: &mut S, sev: &str, msg: &str) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.push(b'S');
    body.extend_from_slice(sev.as_bytes());
    body.push(0);
    body.push(b'M');
    body.extend_from_slice(msg.as_bytes());
    body.push(0);
    body.push(0);
    write_frame(s, b'N', &body).await
}

pub(super) async fn read_msg<S: AsyncRead + Unpin>(s: &mut S) -> std::io::Result<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    s.read_exact(&mut hdr).await?;
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    let mut body = vec![0u8; len.saturating_sub(4)];
    if !body.is_empty() {
        s.read_exact(&mut body).await?;
    }
    Ok((hdr[0], body))
}

async fn send_row_desc<S: AsyncWrite + Unpin>(s: &mut S, cols: &[ExtCol]) -> std::io::Result<()> {
    let mut body = Vec::new();
    body.extend_from_slice(&i16::try_from(cols.len()).unwrap().to_be_bytes());
    for col in cols {
        body.extend_from_slice(col.name.as_bytes());
        body.push(0);
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(&0i16.to_be_bytes());
        body.extend_from_slice(&col.oid.to_be_bytes());
        body.extend_from_slice(&(-1i16).to_be_bytes());
        body.extend_from_slice(&(-1i32).to_be_bytes());
        body.extend_from_slice(&0i16.to_be_bytes());
    }
    write_frame(s, b'T', &body).await
}

pub(super) async fn run_action<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    action: ExtAction,
    obs: &Arc<Mutex<ExtObserved>>,
    cn: &Arc<Notify>,
    tx_status: &mut u8,
) -> std::io::Result<()> {
    match action {
        ExtAction::Rows { cols, rows, notices, tag } => {
            for (sev, msg) in notices {
                send_notice(s, &sev, &msg).await?;
            }
            if cols.is_empty() {
                write_frame(s, b'n', &[]).await?;
            } else {
                send_row_desc(s, &cols).await?;
                for row in rows {
                    let mut body = Vec::new();
                    body.extend_from_slice(&i16::try_from(row.len()).unwrap().to_be_bytes());
                    for cell in row {
                        match cell {
                            None => body.extend_from_slice(&(-1i32).to_be_bytes()),
                            Some(bytes) => {
                                body.extend_from_slice(&i32::try_from(bytes.len()).unwrap().to_be_bytes());
                                body.extend_from_slice(&bytes);
                            }
                        }
                    }
                    write_frame(s, b'D', &body).await?;
                }
            }
            let mut cbody = tag.into_bytes();
            cbody.push(0);
            write_frame(s, b'C', &cbody).await?;
        }
        ExtAction::HugeCell { oid, prefix, total_bytes, fill } => {
            send_row_desc(s, &[ExtCol { name: "big".to_owned(), oid }]).await?;
            let body_len = u32::try_from(4 + 2 + 4 + total_bytes).unwrap();
            let mut hdr = [0u8; 5];
            hdr[0] = b'D';
            hdr[1..].copy_from_slice(&body_len.to_be_bytes());
            s.write_all(&hdr).await?;
            s.write_all(&1i16.to_be_bytes()).await?;
            s.write_all(&i32::try_from(total_bytes).unwrap().to_be_bytes()).await?;
            s.write_all(&prefix).await?;
            let chunk = vec![fill; 64 * 1024];
            let mut rem = total_bytes - prefix.len();
            while rem > 0 {
                let n = rem.min(chunk.len());
                s.write_all(&chunk[..n]).await?;
                rem -= n;
            }
            s.flush().await?;
            write_frame(s, b'C', b"SELECT 1\0").await?;
        }
        ExtAction::ManyRows { oid, count, cell_len, fill } => {
            send_row_desc(s, &[ExtCol { name: "v".to_owned(), oid }]).await?;
            let data = vec![fill; cell_len];
            let mut row = Vec::with_capacity(6 + cell_len);
            row.extend_from_slice(&1i16.to_be_bytes());
            row.extend_from_slice(&i32::try_from(cell_len).unwrap().to_be_bytes());
            row.extend_from_slice(&data);
            for _ in 0..count {
                write_frame(s, b'D', &row).await?;
            }
            write_frame(s, b'C', format!("SELECT {count}\0").as_bytes()).await?;
        }
        ExtAction::SetParam { name, value } => {
            write_frame(s, b'n', &[]).await?;
            send_param(s, &name, &value).await?;
            write_frame(s, b'C', b"SET\0").await?;
        }
        ExtAction::CopyIn => {
            write_frame(s, b'n', &[]).await?;
            write_frame(s, b'G', &[0u8, 0, 0]).await?;
            if read_msg(s).await?.0 == b'f' {
                obs.lock().unwrap().saw_copy_fail = true;
            }
            send_error(s, "57014", "COPY from stdin failed", 0).await?;
            *tx_status = b'I';
        }
        ExtAction::CopyInEarlyError => {
            write_frame(s, b'n', &[]).await?;
            write_frame(s, b'G', &[0u8, 0, 0]).await?;
            // Model server erroring immediately without reading CopyFail: outer loop ignores b'f'
            // and answers the single b'S' with ReadyForQuery.
            send_error(s, "42809", "cannot copy to view", 0).await?;
            *tx_status = b'I';
        }
        ExtAction::CopyOut { data_bytes } => {
            write_frame(s, b'n', &[]).await?;
            write_frame(s, b'H', &[0u8, 0, 0]).await?;
            let body_len = u32::try_from(4 + data_bytes).unwrap();
            let mut hdr = [0u8; 5];
            hdr[0] = b'd';
            hdr[1..].copy_from_slice(&body_len.to_be_bytes());
            s.write_all(&hdr).await?;
            let chunk = vec![b'a'; 64 * 1024];
            let mut rem = data_bytes;
            while rem > 0 {
                let n = rem.min(chunk.len());
                s.write_all(&chunk[..n]).await?;
                rem -= n;
            }
            s.flush().await?;
            write_frame(s, b'c', &[]).await?;
            write_frame(s, b'C', b"COPY 1\0").await?;
        }
        ExtAction::CopyBoth => {
            write_frame(s, b'n', &[]).await?;
            write_frame(s, b'W', &[0u8, 0, 0]).await?;
            if read_msg(s).await?.0 == b'f' {
                obs.lock().unwrap().saw_copy_fail = true;
            }
            send_error(s, "57014", "COPY both failed", 0).await?;
        }
        ExtAction::Error { sqlstate, message, position } => {
            write_frame(s, b'n', &[]).await?;
            send_error(s, &sqlstate, &message, position).await?;
        }
        ExtAction::FatalErrorDrop { sqlstate, message } => {
            write_frame(s, b'n', &[]).await?;
            send_error(s, &sqlstate, &message, 0).await?;
            // Clean FIN shutdown so loopback delivers ErrorResponse before EOF (as PG FATAL does).
            let _ = s.shutdown().await;
            return Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "fatal drop"));
        }
        ExtAction::WaitCancel => {
            cn.notified().await;
            send_error(s, "57014", "canceling statement due to user request", 0).await?;
        }
        ExtAction::WaitCancelThenOk => {
            cn.notified().await;
            send_row_desc(s, &[ExtCol { name: "r".to_owned(), oid: 25 }]).await?;
            let mut row = Vec::with_capacity(8);
            row.extend_from_slice(&1i16.to_be_bytes());
            row.extend_from_slice(&2i32.to_be_bytes());
            row.extend_from_slice(b"ok");
            write_frame(s, b'D', &row).await?;
            write_frame(s, b'C', b"SELECT 1\0").await?;
        }
        ExtAction::HangForever => std::future::pending::<()>().await,
        ExtAction::DropSocket => return Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "dropped")),
        ExtAction::OversizedNotice => {
            let mut hdr = [0u8; 5];
            hdr[0] = b'N';
            hdr[1..].copy_from_slice(&(2u32 * 1024 * 1024).to_be_bytes());
            s.write_all(&hdr).await?;
            s.flush().await?;
        }
    }
    Ok(())
}
