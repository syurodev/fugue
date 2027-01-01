//! Extra fake-server tests for FUG-672 review fixes:
//! - Missing source row from lookup sets `source_lookup_failed = true` for sourced columns.
//! - `COMMIT AND CHAIN` and `ROLLBACK AND CHAIN` drop cache while `tx_status` stays `b'T'`.
//! - Session close while `ddl_in_tx` is set drops cache on teardown.
//! - `CancelQuery` and `Close` stay live during a stalled column source lookup.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::{draft, Fixture};
use crate::catalog::cache::CatalogKey;
use crate::catalog::model::SchemaList;
use crate::{Auth, RunInput, SslChoice, SslMode};

struct FakeExtraPg {
    addr: SocketAddr,
    stall_source: Arc<AtomicBool>,
    empty_source: Arc<AtomicBool>,
    source_entered: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for FakeExtraPg {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn wf(s: &mut tokio::net::TcpStream, tag: u8, body: &[u8]) {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

async fn write_rd(s: &mut tokio::net::TcpStream, fields: &[(&str, u32, i16, u32)]) {
    let mut body = Vec::new();
    body.extend_from_slice(&i16::try_from(fields.len()).unwrap().to_be_bytes());
    for &(name, table_oid, attr_num, type_oid) in fields {
        body.extend_from_slice(name.as_bytes());
        body.push(0);
        body.extend_from_slice(&table_oid.to_be_bytes());
        body.extend_from_slice(&attr_num.to_be_bytes());
        body.extend_from_slice(&type_oid.to_be_bytes());
        body.extend_from_slice(&4i16.to_be_bytes());
        body.extend_from_slice(&(-1i32).to_be_bytes());
        body.extend_from_slice(&0i16.to_be_bytes());
    }
    wf(s, b'T', &body).await;
}

async fn read_msg(s: &mut tokio::net::TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    s.read_exact(&mut hdr).await.ok()?;
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    let mut body = vec![0u8; len.saturating_sub(4)];
    if !body.is_empty() {
        s.read_exact(&mut body).await.ok()?;
    }
    Some((hdr[0], body))
}

fn cstr(b: &[u8]) -> &str {
    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
    std::str::from_utf8(&b[..end]).unwrap_or("")
}

fn next_tx(sql: &str, cur: u8) -> u8 {
    let u = sql.to_ascii_uppercase();
    let chained = (u.starts_with("COMMIT") || u.starts_with("ROLLBACK")) && u.contains("CHAIN") && !u.contains("NO CHAIN");
    if u.starts_with("BEGIN") || chained {
        b'T'
    } else if u.starts_with("COMMIT") || u.starts_with("ROLLBACK") {
        b'I'
    } else {
        cur
    }
}

impl FakeExtraPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stall_source = Arc::new(AtomicBool::new(false));
        let empty_source = Arc::new(AtomicBool::new(false));
        let source_entered = Arc::new(Notify::new());
        let (st2, es2, se2) = (Arc::clone(&stall_source), Arc::clone(&empty_source), Arc::clone(&source_entered));
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let (st, es, se) = (Arc::clone(&st2), Arc::clone(&es2), Arc::clone(&se2));
                tokio::spawn(async move {
                    let mut hdr = [0u8; 8];
                    if s.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                    let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                    if len == 16 && code == 8087_7102 {
                        let mut rest = [0u8; 8];
                        let _ = s.read_exact(&mut rest).await;
                        return;
                    }
                    if len > 8 {
                        let mut rest = vec![0u8; len - 8];
                        let _ = s.read_exact(&mut rest).await;
                    }
                    wf(&mut s, b'R', &0i32.to_be_bytes()).await;
                    wf(&mut s, b'S', b"client_encoding\0UTF8\0").await;
                    wf(&mut s, b'S', b"standard_conforming_strings\0on\0").await;
                    wf(&mut s, b'K', &[0, 0, 0, 1, 0, 0, 0, 2]).await;
                    wf(&mut s, b'Z', b"I").await;
                    let mut tx = b'I';
                    let mut sqls = Vec::new();
                    let mut described = false;
                    let mut last_sql = String::new();
                    while let Some((tag, body)) = read_msg(&mut s).await {
                        match tag {
                            b'X' => return,
                            b'Q' => {
                                tx = next_tx(cstr(&body), tx);
                                wf(&mut s, b'C', b"OK\0").await;
                                wf(&mut s, b'Z', &[tx]).await;
                            }
                            b'P' => {
                                let end = body.iter().position(|&b| b == 0).unwrap_or(0);
                                let sql = cstr(&body[end + 1..]).to_owned();
                                last_sql = sql.clone();
                                sqls.push(sql);
                            }
                            b'D' => described = true,
                            b'C' => wf(&mut s, b'3', &[]).await,
                            b'H' => {
                                let sql = last_sql.clone();
                                if described {
                                    wf(&mut s, b'1', &[]).await;
                                    wf(&mut s, b'2', &[]).await;
                                    if sql.contains("src_tbl") {
                                        write_rd(&mut s, &[("id", 200, 1, 23)]).await;
                                    } else {
                                        wf(&mut s, b'n', &[]).await;
                                        tx = next_tx(&sql, tx);
                                        wf(&mut s, b'C', b"OK\0").await;
                                    }
                                    described = false;
                                } else if sql.contains("src_tbl") {
                                    wf(&mut s, b'C', b"SELECT 0\0").await;
                                } else {
                                    tx = next_tx(&sql, tx);
                                    wf(&mut s, b'C', b"OK\0").await;
                                }
                                sqls.clear();
                            }
                            b'S' => {
                                for sql in sqls.drain(..) {
                                    wf(&mut s, b'1', &[]).await;
                                    wf(&mut s, b'2', &[]).await;
                                    if sql.contains("pg_catalog.pg_inherits") {
                                        se.notify_waiters();
                                        if st.load(Ordering::SeqCst) {
                                            std::future::pending::<()>().await;
                                        }
                                        let _ = es.load(Ordering::SeqCst);
                                        wf(&mut s, b'C', b"SELECT 0\0").await;
                                    } else {
                                        tx = next_tx(&sql, tx);
                                        wf(&mut s, b'C', b"OK\0").await;
                                    }
                                }
                                wf(&mut s, b'Z', &[tx]).await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        Self { addr, stall_source, empty_source, source_entered, task }
    }
}

fn pg_draft(port: u16) -> crate::Draft {
    let mut d = draft("sess-src-extra");
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "app".to_owned();
    d.settings.database = "shop".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.auth = Some(Auth::None);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

fn run_in(session_id: &str, sql: &str) -> RunInput {
    RunInput {
        session_id: session_id.to_owned(),
        workspace_id: String::new(),
        sql: sql.to_owned(),
        page_rows: 1,
        acknowledged_warning: false,
    }
}

fn seed_cache(f: &Fixture, conn_id: &str) {
    let ep = f.db.catalog.epoch(conn_id);
    f.db.catalog.store(CatalogKey::new(conn_id, "", ""), 1, 0, ep, 64, |e, _| {
        e.schemas = Some(Arc::new(SchemaList::default()));
        true
    });
}

fn cache_present(f: &Fixture, conn_id: &str) -> bool {
    f.db.catalog.stats().0 > 0 && f.db.catalog.read(&CatalogKey::new(conn_id, "", ""), 1, 0, |e| e.schemas.clone()).is_some()
}

#[tokio::test]
async fn missing_row_chained_tx_teardown_and_live_cancel_during_lookup() {
    let pg = FakeExtraPg::start().await;
    let f = Fixture::new().await;
    let saved = f.save(pg_draft(pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&saved.id, "", "").await.unwrap();

    // Lookup succeeds with 0 rows -> sourced column still gets source_lookup_failed = true.
    pg.empty_source.store(true, Ordering::SeqCst);
    let miss = f.db.run_query(run_in(&sess.session_id, "SELECT id FROM src_tbl")).await.unwrap();
    assert!(miss.results[0].error.is_none());
    assert!(miss.results[0].columns[0].source_lookup_failed);

    // COMMIT AND CHAIN and ROLLBACK AND CHAIN keep tx_status = 'T' and still drop cache.
    for verb in ["COMMIT AND CHAIN", "ROLLBACK AND CHAIN"] {
        let _ = f.db.run_query(run_in(&sess.session_id, "BEGIN")).await.unwrap();
        let _ = f.db.run_query(run_in(&sess.session_id, "CREATE TABLE ch (id int)")).await.unwrap();
        seed_cache(&f, &saved.id);
        let _ = f.db.run_query(run_in(&sess.session_id, verb)).await.unwrap();
        assert!(!cache_present(&f, &saved.id), "{verb} after DDL must drop cache");
    }

    // CancelQuery during a stalled source lookup cancels promptly without waiting for 3s timeout.
    pg.stall_source.store(true, Ordering::SeqCst);
    let entered = pg.source_entered.notified();
    let db2 = Arc::clone(&f.db);
    let sid2 = sess.session_id.clone();
    let query_task = tokio::spawn(async move { db2.run_query(run_in(&sid2, "SELECT id FROM src_tbl")).await });
    tokio::time::timeout(Duration::from_secs(2), entered).await.unwrap();
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    let canceled = tokio::time::timeout(Duration::from_secs(1), query_task).await.unwrap().unwrap().unwrap();
    assert_eq!(canceled.results[0].error.as_ref().unwrap().error_code, Code::Canceled);

    // Close during a stalled source lookup closes promptly.
    pg.stall_source.store(true, Ordering::SeqCst);
    let entered2 = pg.source_entered.notified();
    let db3 = Arc::clone(&f.db);
    let sid3 = sess.session_id.clone();
    let query_task2 = tokio::spawn(async move { db3.run_query(run_in(&sid3, "SELECT id FROM src_tbl")).await });
    tokio::time::timeout(Duration::from_secs(2), entered2).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), f.db.close_session(&sess.session_id, "")).await.unwrap().unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(1), query_task2).await.unwrap();

    // Session teardown while ddl_in_tx is set drops cache.
    let sess2 = f.db.open_session(&saved.id, "", "").await.unwrap();
    let _ = f.db.run_query(run_in(&sess2.session_id, "BEGIN")).await.unwrap();
    let _ = f.db.run_query(run_in(&sess2.session_id, "CREATE TABLE td (id int)")).await.unwrap();
    seed_cache(&f, &saved.id);
    assert!(cache_present(&f, &saved.id));
    f.db.close_session(&sess2.session_id, "").await.unwrap();
    assert!(!cache_present(&f, &saved.id), "closing session with ddl_in_tx must drop cache");

    f.db.close().await;
}
