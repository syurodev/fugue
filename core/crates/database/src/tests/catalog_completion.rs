//! Unit and fake-server tests for `CompletionSnapshot`: array escaping, schema caps, hidden
//! schemas, 20k-column / 2 MiB caps without partial tables, no caching of truncated batches, and
//! <= 8 round trips for many uncached schemas.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use fugue_platform::errcode::Code;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use super::{draft, Fixture};
use crate::catalog::cache::CatalogKey;
use crate::catalog::completion::{format_pg_text_array, MAX_COMPLETION_BYTES, MAX_COMPLETION_COLUMNS};
use crate::catalog::model::{WARN_NOT_VISIBLE, WARN_SKIPPED_NAME, WARN_TRUNCATED};
use crate::model::MAX_FILTER_ENTRIES;
use crate::{Auth, SslChoice, SslMode};

#[test]
fn format_pg_text_array_escapes_quotes_and_backslashes() {
    assert_eq!(format_pg_text_array(&["public", r#"a"b\c"#]), r#"{"public","a\"b\\c"}"#);
    assert_eq!(format_pg_text_array(&[]), "{}");
}

struct FakeCompPg {
    addr: SocketAddr,
    round_trips: Arc<AtomicUsize>,
    truncate_batch: Arc<AtomicBool>,
    big_bytes: Arc<AtomicBool>,
    edge_mode: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

impl Drop for FakeCompPg {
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

async fn write_row(s: &mut tokio::net::TcpStream, cols: &[Option<&[u8]>]) {
    let mut body = Vec::new();
    body.extend_from_slice(&i16::try_from(cols.len()).unwrap().to_be_bytes());
    for col in cols {
        match col {
            Some(bytes) => {
                body.extend_from_slice(&i32::try_from(bytes.len()).unwrap().to_be_bytes());
                body.extend_from_slice(bytes);
            }
            None => body.extend_from_slice(&(-1i32).to_be_bytes()),
        }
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

impl FakeCompPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let round_trips = Arc::new(AtomicUsize::new(0));
        let truncate_batch = Arc::new(AtomicBool::new(false));
        let big_bytes = Arc::new(AtomicBool::new(false));
        let edge_mode = Arc::new(AtomicBool::new(false));
        let (rt2, tb2, bb2, em2) = (Arc::clone(&round_trips), Arc::clone(&truncate_batch), Arc::clone(&big_bytes), Arc::clone(&edge_mode));
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let (rt, tb, bb, em) = (Arc::clone(&rt2), Arc::clone(&tb2), Arc::clone(&bb2), Arc::clone(&em2));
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
                    write_frame(&mut s, b'Z', b"I").await;
                    let mut tx = b'I';
                    let mut sqls = Vec::new();
                    while let Some((tag, body)) = read_msg(&mut s).await {
                        match tag {
                            b'X' => return,
                            b'Q' => {
                                rt.fetch_add(1, Ordering::SeqCst);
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
                                sqls.push(cstr(&body[end + 1..]).to_owned());
                            }
                            b'S' => {
                                rt.fetch_add(1, Ordering::SeqCst);
                                for sql in sqls.drain(..) {
                                    write_frame(&mut s, b'1', &[]).await;
                                    write_frame(&mut s, b'2', &[]).await;
                                    if sql.contains("nspname = ANY($1::text[])") && sql.contains("has_schema_privilege") {
                                        for i in 0..20 {
                                            let n = format!("s{i:02}");
                                            write_row(&mut s, &[Some(n.as_bytes()), Some(b"t")]).await;
                                        }
                                    } else if sql.contains("ORDER BY n.nspname, c.relname, a.attnum") {
                                        if em.load(Ordering::SeqCst) {
                                            // Zero-column table + table with invalid column name.
                                            write_row(&mut s, &[Some(b"s00"), Some(b"empty_tbl"), Some(b"r"), None, None]).await;
                                            write_row(
                                                &mut s,
                                                &[Some(b"s00"), Some(b"bad_tbl"), Some(b"r"), Some(b"good_col"), Some(b"text")],
                                            )
                                            .await;
                                            write_row(
                                                &mut s,
                                                &[Some(b"s00"), Some(b"bad_tbl"), Some(b"r"), Some(&[0xFF, 0xFE][..]), Some(b"text")],
                                            )
                                            .await;
                                        } else if tb.load(Ordering::SeqCst) {
                                            for i in 0..=MAX_COMPLETION_COLUMNS {
                                                let tbl = format!("t_{:04}", i / 3);
                                                let col = format!("c_{i}");
                                                write_row(
                                                    &mut s,
                                                    &[Some(b"s00"), Some(tbl.as_bytes()), Some(b"r"), Some(col.as_bytes()), Some(b"text")],
                                                )
                                                .await;
                                            }
                                        } else if bb.load(Ordering::SeqCst) {
                                            let big_type = "x".repeat(3500);
                                            for i in 0..700 {
                                                let tbl = format!("bt_{:03}", i / 2);
                                                let col = format!("c_{i}");
                                                write_row(
                                                    &mut s,
                                                    &[
                                                        Some(b"s00"),
                                                        Some(tbl.as_bytes()),
                                                        Some(b"r"),
                                                        Some(col.as_bytes()),
                                                        Some(big_type.as_bytes()),
                                                    ],
                                                )
                                                .await;
                                            }
                                        } else {
                                            for i in 0..20 {
                                                let n = format!("s{i:02}");
                                                write_row(
                                                    &mut s,
                                                    &[Some(n.as_bytes()), Some(b"items"), Some(b"r"), Some(b"id"), Some(b"integer")],
                                                )
                                                .await;
                                            }
                                        }
                                    }
                                    write_frame(&mut s, b'C', b"SELECT\0").await;
                                }
                                write_frame(&mut s, b'Z', &[tx]).await;
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        Self { addr, round_trips, truncate_batch, big_bytes, edge_mode, task }
    }
}

fn pg_draft(port: u16, filter: Vec<String>) -> crate::Draft {
    let mut d = draft("comp-fake");
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "app".to_owned();
    d.settings.database = "shop".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.settings.schema_filter = filter;
    d.auth = Some(Auth::None);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

#[tokio::test]
async fn completion_batch_round_trips_caps_and_cache_rules() {
    let pg = FakeCompPg::start().await;
    let f = Fixture::new().await;
    let saved = f.save(pg_draft(pg.addr.port(), vec!["s*".to_owned()]), "").await.unwrap();

    // > 64 requested schemas is rejected.
    let too_many: Vec<String> = (0..=MAX_FILTER_ENTRIES).map(|i| format!("s{i:02}")).collect();
    assert_eq!(f.db.completion_snapshot(&saved.id, "", "", &too_many).await.unwrap_err().code(), Code::InvalidArgument);

    // 20 uncached schemas + 1 hidden schema: <= 8 round trips, hidden emits not_visible.
    let mut asked: Vec<String> = (0..20).map(|i| format!("s{i:02}")).collect();
    asked.push("hidden".to_owned());
    pg.round_trips.store(0, Ordering::SeqCst);
    let snap = f.db.completion_snapshot(&saved.id, "", "", &asked).await.unwrap();
    let trips = pg.round_trips.load(Ordering::SeqCst);
    assert!(trips <= 8, "CompletionSnapshot took {trips} round trips (limit 8)");
    assert_eq!(snap.schemas.len(), 20);
    assert!(!snap.truncated);
    assert!(snap.warnings.iter().any(|w| w.code == WARN_NOT_VISIBLE && w.schema == "hidden"));

    // Truncated batch (> 20,000 columns) asked out of order: unread schemas omitted, not empty.
    f.db.refresh_schema(&saved.id, "", "", "").await.unwrap();
    pg.truncate_batch.store(true, Ordering::SeqCst);
    let cut = f.db.completion_snapshot(&saved.id, "", "", &["s02".to_owned(), "s00".to_owned(), "s01".to_owned()]).await.unwrap();
    assert!(cut.truncated);
    assert_eq!(cut.schemas.len(), 1, "unread schemas s01/s02 must be omitted, not emitted empty");
    assert_eq!(cut.schemas[0].name.name, "s00");
    assert!(cut.warnings.iter().any(|w| w.code == WARN_TRUNCATED && w.schema == "s00"));
    assert!(cut.warnings.iter().any(|w| w.code == WARN_TRUNCATED && w.schema == "s02"));
    assert!(cut.warnings.iter().any(|w| w.code == WARN_TRUNCATED && w.schema == "s01"));
    for t in &cut.schemas[0].tables {
        assert_eq!(t.columns.len(), 3, "no table may appear with partial columns");
    }
    let key = CatalogKey::new(&saved.id, "", "s00");
    assert!(f
        .db
        .catalog
        .read(&key, 1, saved.updated_at.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64, |e| e.columns.clone())
        .is_none());

    // Zero-column tables listed; table with bad column name skipped with skipped_name (never partial).
    pg.truncate_batch.store(false, Ordering::SeqCst);
    pg.edge_mode.store(true, Ordering::SeqCst);
    let edges = f.db.completion_snapshot(&saved.id, "", "", &["s00".to_owned()]).await.unwrap();
    assert!(edges.schemas[0].tables.iter().any(|t| t.name.name == "empty_tbl" && t.columns.is_empty()));
    assert!(!edges.schemas[0].tables.iter().any(|t| t.name.name == "bad_tbl"));
    assert!(edges.warnings.iter().any(|w| w.code == WARN_SKIPPED_NAME && w.object == "bad_tbl"));

    // 2 MiB byte cap: stops with truncated=true and never emits a partial table or empty overflow schema.
    f.db.refresh_schema(&saved.id, "", "", "").await.unwrap();
    pg.edge_mode.store(false, Ordering::SeqCst);
    pg.big_bytes.store(true, Ordering::SeqCst);
    let bytes_cut = f.db.completion_snapshot(&saved.id, "", "", &["s00".to_owned(), "s01".to_owned()]).await.unwrap();
    assert!(bytes_cut.truncated);
    assert!(bytes_cut.warnings.iter().any(|w| w.code == WARN_TRUNCATED));
    assert_eq!(bytes_cut.schemas.len(), 1);
    for t in &bytes_cut.schemas[0].tables {
        assert_eq!(t.columns.len(), 2, "byte cap must not emit partial table");
    }
    let est_bytes: usize = bytes_cut.schemas[0]
        .tables
        .iter()
        .flat_map(|t| t.columns.iter())
        .map(|c| c.name.name.len() + c.name.display.len() + c.col_type.len() + 16)
        .sum();
    assert!(est_bytes <= MAX_COMPLETION_BYTES);

    f.db.close().await;
}
