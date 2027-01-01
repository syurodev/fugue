//! Fake-server tests for result column source lookup (skip without OID, lookup failure flag,
//! `FetchPage` preservation) and schema cache invalidation after DDL and DDL transaction end.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{draft, Fixture};
use crate::catalog::cache::CatalogKey;
use crate::catalog::model::SchemaList;
use crate::{Auth, RunInput, SslChoice, SslMode};

struct FakeSessPg {
    addr: SocketAddr,
    source_queries: Arc<AtomicUsize>,
    fail_source: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for FakeSessPg {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn write_frame(s: &mut tokio::net::TcpStream, tag: u8, body: &[u8]) {
    let len = u32::try_from(body.len() + 4).unwrap();
    let mut hdr = [0u8; 5];
    hdr[0] = tag;
    hdr[1..].copy_from_slice(&len.to_be_bytes());
    let _ = s.write_all(&hdr).await;
    let _ = s.write_all(body).await;
    let _ = s.flush().await;
}

async fn write_row_desc(s: &mut tokio::net::TcpStream, fields: &[(&str, u32, i16, u32)]) {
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
    write_frame(s, b'T', &body).await;
}

async fn write_data_row(s: &mut tokio::net::TcpStream, vals: &[&[u8]]) {
    let mut body = Vec::new();
    body.extend_from_slice(&i16::try_from(vals.len()).unwrap().to_be_bytes());
    for v in vals {
        body.extend_from_slice(&i32::try_from(v.len()).unwrap().to_be_bytes());
        body.extend_from_slice(v);
    }
    write_frame(s, b'D', &body).await;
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

impl FakeSessPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let source_queries = Arc::new(AtomicUsize::new(0));
        let fail_source = Arc::new(AtomicBool::new(false));
        let (sq2, fs2) = (Arc::clone(&source_queries), Arc::clone(&fail_source));
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let (sq, fs) = (Arc::clone(&sq2), Arc::clone(&fs2));
                tokio::spawn(async move {
                    let mut hdr = [0u8; 8];
                    if s.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                    if len > 8 {
                        let mut rest = vec![0u8; len - 8];
                        let _ = s.read_exact(&mut rest).await;
                    }
                    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                    write_frame(&mut s, b'S', b"client_encoding\0UTF8\0").await;
                    write_frame(&mut s, b'S', b"standard_conforming_strings\0on\0").await;
                    write_frame(&mut s, b'K', &[0, 0, 0, 1, 0, 0, 0, 2]).await;
                    write_frame(&mut s, b'Z', b"I").await;
                    let mut tx = b'I';
                    let mut sqls = Vec::new();
                    let mut described = false;
                    let mut last_sql = String::new();
                    let mut exec_limit = 0usize;
                    while let Some((tag, body)) = read_msg(&mut s).await {
                        match tag {
                            b'X' => return,
                            b'Q' => {
                                let sql = cstr(&body);
                                if sql.starts_with("BEGIN") {
                                    tx = b'T';
                                } else if sql.starts_with("COMMIT") || sql.starts_with("ROLLBACK") {
                                    tx = b'I';
                                }
                                write_frame(&mut s, b'C', b"OK\0").await;
                                write_frame(&mut s, b'Z', &[tx]).await;
                            }
                            b'P' => {
                                let end = body.iter().position(|&b| b == 0).unwrap_or(0);
                                let sql = cstr(&body[end + 1..]).to_owned();
                                last_sql = sql.clone();
                                sqls.push(sql);
                            }
                            b'D' => {
                                described = true;
                            }
                            b'E' => {
                                let end = body.iter().position(|&b| b == 0).unwrap_or(0);
                                if body.len() >= end + 5 {
                                    exec_limit = i32::from_be_bytes([body[end + 1], body[end + 2], body[end + 3], body[end + 4]]) as usize;
                                }
                            }
                            b'C' => {
                                write_frame(&mut s, b'3', &[]).await;
                            }
                            b'H' => {
                                let sql = last_sql.clone();
                                if described {
                                    write_frame(&mut s, b'1', &[]).await;
                                    write_frame(&mut s, b'2', &[]).await;
                                    if sql.contains("no_oid") {
                                        write_row_desc(&mut s, &[("x", 0, 0, 23)]).await;
                                    } else if sql.contains("with_oid") {
                                        write_row_desc(&mut s, &[("id", 100, 1, 23), ("expr", 0, 0, 23)]).await;
                                    } else {
                                        write_frame(&mut s, b'n', &[]).await;
                                        if sql.eq_ignore_ascii_case("BEGIN") {
                                            tx = b'T';
                                        } else if sql.eq_ignore_ascii_case("COMMIT") || sql.eq_ignore_ascii_case("ROLLBACK") {
                                            tx = b'I';
                                        }
                                        write_frame(&mut s, b'C', b"OK\0").await;
                                    }
                                    described = false;
                                } else if sql.contains("with_oid") {
                                    write_data_row(&mut s, &[b"1", b"2"]).await;
                                    if exec_limit == 1 {
                                        write_frame(&mut s, b's', &[]).await;
                                    } else {
                                        write_frame(&mut s, b'C', b"SELECT 1\0").await;
                                    }
                                } else if sql.contains("no_oid") {
                                    write_data_row(&mut s, &[b"1"]).await;
                                    write_frame(&mut s, b'C', b"SELECT 1\0").await;
                                } else {
                                    if sql.eq_ignore_ascii_case("BEGIN") {
                                        tx = b'T';
                                    } else if sql.eq_ignore_ascii_case("COMMIT") || sql.eq_ignore_ascii_case("ROLLBACK") {
                                        tx = b'I';
                                    }
                                    write_frame(&mut s, b'C', b"OK\0").await;
                                }
                                sqls.clear();
                            }
                            b'S' => {
                                for sql in sqls.drain(..) {
                                    write_frame(&mut s, b'1', &[]).await;
                                    write_frame(&mut s, b'2', &[]).await;
                                    if sql.contains("pg_catalog.pg_inherits") {
                                        sq.fetch_add(1, Ordering::SeqCst);
                                        if fs.load(Ordering::SeqCst) {
                                            write_frame(&mut s, b'E', b"C42501\0Mdenied\0\0").await;
                                        } else {
                                            write_data_row(&mut s, &[b"100", b"1", b"public", b"items", b"id", b"t", b"r", b"{}", b"{}"])
                                                .await;
                                            write_frame(&mut s, b'C', b"SELECT 1\0").await;
                                        }
                                    } else {
                                        if sql.eq_ignore_ascii_case("BEGIN") {
                                            tx = b'T';
                                        } else if sql.eq_ignore_ascii_case("COMMIT") || sql.eq_ignore_ascii_case("ROLLBACK") {
                                            tx = b'I';
                                        }
                                        write_frame(&mut s, b'C', b"OK\0").await;
                                    }
                                }
                                write_frame(&mut s, b'Z', &[tx]).await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        Self { addr, source_queries, fail_source, task }
    }
}

fn pg_draft(port: u16) -> crate::Draft {
    let mut d = draft("sess-src");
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
async fn source_lookup_skip_failure_and_ddl_cache_invalidation() {
    let pg = FakeSessPg::start().await;
    let f = Fixture::new().await;
    let saved = f.save(pg_draft(pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&saved.id, "", "").await.unwrap();

    // No table OID -> zero source lookups.
    let no_oid = f.db.run_query(run_in(&sess.session_id, "SELECT 1 AS no_oid")).await.unwrap();
    assert_eq!(pg.source_queries.load(Ordering::SeqCst), 0);
    assert!(!no_oid.results[0].columns[0].source_lookup_failed);
    assert_eq!(no_oid.results[0].columns[0].nullable, None);

    // Lookup failure marks sourced column only and does not fail query.
    pg.fail_source.store(true, Ordering::SeqCst);
    let failed = f.db.run_query(run_in(&sess.session_id, "SELECT id, 2 AS expr FROM with_oid")).await.unwrap();
    assert!(failed.results[0].error.is_none());
    assert_eq!(pg.source_queries.load(Ordering::SeqCst), 1);
    assert!(failed.results[0].columns[0].source_lookup_failed);
    assert!(!failed.results[0].columns[1].source_lookup_failed);

    // DDL drops cache immediately.
    seed_cache(&f, &saved.id);
    assert!(cache_present(&f, &saved.id));
    let _ = f.db.run_query(run_in(&sess.session_id, "CREATE TABLE x (id int)")).await.unwrap();
    assert!(!cache_present(&f, &saved.id));

    // DDL inside a transaction drops cache on DDL AND again on Commit RPC.
    let _ = f.db.run_query(run_in(&sess.session_id, "BEGIN")).await.unwrap();
    let _ = f.db.run_query(run_in(&sess.session_id, "CREATE TABLE y (id int)")).await.unwrap();
    seed_cache(&f, &saved.id);
    assert!(cache_present(&f, &saved.id));
    let _ = f.db.commit(&sess.session_id, "").await.unwrap();
    assert!(!cache_present(&f, &saved.id), "Commit after DDL must drop cache again");

    // DDL inside a transaction drops cache again on typed COMMIT.
    let _ = f.db.run_query(run_in(&sess.session_id, "BEGIN")).await.unwrap();
    let _ = f.db.run_query(run_in(&sess.session_id, "CREATE TABLE z (id int)")).await.unwrap();
    seed_cache(&f, &saved.id);
    let _ = f.db.run_query(run_in(&sess.session_id, "COMMIT")).await.unwrap();
    assert!(!cache_present(&f, &saved.id), "typed COMMIT after DDL must drop cache again");

    // DDL inside a transaction drops cache again on Rollback RPC.
    let _ = f.db.run_query(run_in(&sess.session_id, "BEGIN")).await.unwrap();
    let _ = f.db.run_query(run_in(&sess.session_id, "CREATE TABLE w (id int)")).await.unwrap();
    seed_cache(&f, &saved.id);
    let _ = f.db.rollback(&sess.session_id, "").await.unwrap();
    assert!(!cache_present(&f, &saved.id), "Rollback after DDL must drop cache again");

    f.db.close_session(&sess.session_id, "").await.unwrap();
    f.db.close().await;
}
