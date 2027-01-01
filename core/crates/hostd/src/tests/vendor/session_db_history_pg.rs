//! Minimal fake PostgreSQL server for `session_db_history` tests (handles startup, role check,
//! and simple/extended query framing with a toggleable powerful-role flag).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

async fn pg_frame(s: &mut TcpStream, tag: u8, body: &[u8]) -> std::io::Result<()> {
    s.write_u8(tag).await?;
    s.write_all(&i32::try_from(body.len() + 4).unwrap().to_be_bytes()).await?;
    s.write_all(body).await?;
    s.flush().await
}

pub(super) async fn start_role_pg(powerful: Arc<AtomicBool>) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let powerful = Arc::clone(&powerful);
            tokio::spawn(async move {
                let mut hdr = [0u8; 8];
                if s.read_exact(&mut hdr).await.is_err() {
                    return;
                }
                let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                let mut rest = vec![0u8; len.saturating_sub(8)];
                let _ = s.read_exact(&mut rest).await;
                let _ = pg_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                let _ = pg_frame(&mut s, b'S', b"client_encoding\0UTF8\0").await;
                let _ = pg_frame(&mut s, b'S', b"standard_conforming_strings\0on\0").await;
                let _ = pg_frame(&mut s, b'K', &[0, 0, 0, 1, 0, 0, 0, 2]).await;
                let _ = pg_frame(&mut s, b'Z', b"I").await;
                let mut cur_sql = String::new();
                let mut tx = b'I';
                while let Ok(tag) = s.read_u8().await {
                    let Ok(mlen) = s.read_i32().await else { break };
                    let mut body = vec![0u8; (mlen as usize).saturating_sub(4)];
                    if !body.is_empty() && s.read_exact(&mut body).await.is_err() {
                        break;
                    }
                    match tag {
                        b'X' => break,
                        b'Q' => {
                            let q = String::from_utf8_lossy(body.split(|&b| b == 0).next().unwrap_or(&[]));
                            tx = if q.starts_with("BEGIN") { b'T' } else { b'I' };
                            let _ = pg_frame(&mut s, b'C', b"OK\0").await;
                            let _ = pg_frame(&mut s, b'Z', &[tx]).await;
                        }
                        b'P' => {
                            let i = body.iter().position(|&b| b == 0).unwrap_or(0);
                            let after = &body[i + 1..];
                            let e = after.iter().position(|&b| b == 0).unwrap_or(after.len());
                            cur_sql = String::from_utf8_lossy(&after[..e]).into_owned();
                            let _ = pg_frame(&mut s, b'1', &[]).await;
                        }
                        b'B' => {
                            let _ = pg_frame(&mut s, b'2', &[]).await;
                        }
                        b'D' => {
                            let mut t = Vec::new();
                            t.extend_from_slice(&1i16.to_be_bytes());
                            t.extend_from_slice(b"bool\0");
                            t.extend_from_slice(&0u32.to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            t.extend_from_slice(&16u32.to_be_bytes());
                            t.extend_from_slice(&(-1i16).to_be_bytes());
                            t.extend_from_slice(&(-1i32).to_be_bytes());
                            t.extend_from_slice(&0i16.to_be_bytes());
                            let _ = pg_frame(&mut s, b'T', &t).await;
                        }
                        b'C' => {
                            let _ = pg_frame(&mut s, b'3', &[]).await;
                        }
                        b'E' => {
                            if cur_sql.contains("pg_has_role") {
                                let mut d = Vec::new();
                                d.extend_from_slice(&1i16.to_be_bytes());
                                d.extend_from_slice(&1i32.to_be_bytes());
                                d.push(if powerful.load(Ordering::SeqCst) { b't' } else { b'f' });
                                let _ = pg_frame(&mut s, b'D', &d).await;
                            }
                            let _ = pg_frame(&mut s, b'C', b"SELECT 1\0").await;
                        }
                        b'S' => {
                            let _ = pg_frame(&mut s, b'Z', &[tx]).await;
                        }
                        _ => {}
                    }
                }
            });
        }
    });
    (port, task)
}
