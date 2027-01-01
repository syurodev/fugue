//! Unit and fake-server tests for catalog cache bounds, invalidation, stale in-flight reads,
//! round-trip budget, healthy-connection return on refusal, and vault lock cancellation.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_platform::errcode::Code;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::{draft, Fixture};
use crate::catalog::cache::{CatalogCache, CatalogKey, StoreStamp};
use crate::catalog::model::{Ident, Object, ObjectKind, ObjectList, SchemaList, TableDescription, MAX_TABLE_INDEXES, WARN_TRUNCATED};
use crate::{Auth, SslChoice, SslMode};

fn dummy_table(name: &str, pad: usize) -> Arc<TableDescription> {
    Arc::new(TableDescription {
        schema: Ident { name: "public".to_owned(), display: "public".to_owned() },
        name: Ident { name: name.to_owned(), display: name.to_owned() },
        kind: ObjectKind::Table,
        comment: "c".repeat(pad),
        columns: Vec::new(),
        primary_key: None,
        unique_keys: Vec::new(),
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        referenced_by: Vec::new(),
        estimated_rows: 0,
        warnings: Vec::new(),
        comment_truncated: false,
    })
}

#[test]
fn cache_enforces_entry_byte_item_and_table_limits() {
    let cache = CatalogCache::with_limits(4, 1_000, 400, 2);
    let ep = cache.epoch("c1");
    let stamp = |gen, rev, epoch| StoreStamp { gen, rev, epoch };
    // Item over per-item limit is ignored.
    let k0 = CatalogKey::new("c1", "", "s0");
    cache.store_table(k0.clone(), stamp(1, 1, ep), "big", 500, dummy_table("big", 0));
    assert_eq!(cache.stats(), (0, 0));

    // Table map resets when full (max_tables = 2).
    cache.store_table(k0.clone(), stamp(1, 1, ep), "t1", 100, dummy_table("t1", 0));
    cache.store_table(k0.clone(), stamp(1, 1, ep), "t2", 100, dummy_table("t2", 0));
    cache.store_table(k0.clone(), stamp(1, 1, ep), "t3", 100, dummy_table("t3", 0));
    assert!(cache.read(&k0, 1, 1, |e| e.tables.get("t1").cloned()).is_none());
    assert!(cache.read(&k0, 1, 1, |e| e.tables.get("t3").cloned()).is_some());

    // Total byte budget evicts other entries.
    for i in 1..=4 {
        let k = CatalogKey::new("c1", "", &format!("s{i}"));
        cache.store_table(k, stamp(1, 1, ep), "t", 350, dummy_table("t", 0));
    }
    assert!(cache.stats().1 <= 1_000);

    // Mismatched pool gen or record rev drops entry on read.
    let km = CatalogKey::new("c1", "", "mismatch");
    cache.store_table(km.clone(), stamp(1, 10, ep), "t", 100, dummy_table("t", 0));
    assert!(cache.read(&km, 2, 10, |e| e.tables.get("t").cloned()).is_none());
    cache.store_table(km.clone(), stamp(2, 10, ep), "t", 100, dummy_table("t", 0));
    assert!(cache.read(&km, 2, 11, |e| e.tables.get("t").cloned()).is_none());

    // Entry count limit resets when exceeded.
    for i in 0..5 {
        let k = CatalogKey::new("c1", "", &format!("e{i}"));
        cache.store_table(k, stamp(1, 1, ep), "t", 50, dummy_table("t", 0));
    }
    assert!(cache.stats().0 <= 4);

    // Stale epoch refuses store.
    let stale_ep = cache.epoch("c1");
    cache.invalidate("c1", "", "s0", false);
    cache.store_table(CatalogKey::new("c1", "", "s0"), stamp(1, 1, stale_ep), "t", 50, dummy_table("t", 0));
    assert!(cache.read(&CatalogKey::new("c1", "", "s0"), 1, 1, |e| e.tables.get("t").cloned()).is_none());
}

#[test]
fn cache_serves_5000_objects_well_under_one_second() {
    let cache = CatalogCache::default();
    let ep = cache.epoch("c1");
    let key = CatalogKey::new("c1", "", "public");
    let objects: Vec<Object> = (0..5_000)
        .map(|i| {
            let n = format!("table_{i:04}");
            Object { name: Ident { name: n.clone(), display: n }, kind: ObjectKind::Table }
        })
        .collect();
    let list =
        Arc::new(ObjectList { schema: Ident { name: "public".to_owned(), display: "public".to_owned() }, objects, warnings: Vec::new() });
    cache.store(key.clone(), 1, 1, ep, 400_000, |e, _| {
        e.objects = Some(Arc::clone(&list));
        true
    });
    let start = Instant::now();
    let hit = cache.read(&key, 1, 1, |e| e.objects.clone()).unwrap();
    let elapsed = start.elapsed();
    assert_eq!(hit.objects.len(), 5_000);
    assert!(elapsed < Duration::from_secs(1), "cached 5000-table read took {elapsed:?}");
}

struct FakeCatalogPg {
    addr: SocketAddr,
    conns: Arc<AtomicUsize>,
    round_trips: Arc<AtomicUsize>,
    missing_table: Arc<AtomicBool>,
    block_next: Arc<AtomicBool>,
    query_started: Arc<Notify>,
    task: JoinHandle<()>,
}

impl Drop for FakeCatalogPg {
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

async fn read_one_msg(s: &mut tokio::net::TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 5];
    s.read_exact(&mut hdr).await.ok()?;
    let len = u32::from_be_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
    let mut body = vec![0u8; len.saturating_sub(4)];
    if !body.is_empty() {
        s.read_exact(&mut body).await.ok()?;
    }
    Some((hdr[0], body))
}

fn cstr(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).unwrap_or("")
}

impl FakeCatalogPg {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let conns = Arc::new(AtomicUsize::new(0));
        let round_trips = Arc::new(AtomicUsize::new(0));
        let missing_table = Arc::new(AtomicBool::new(false));
        let block_next = Arc::new(AtomicBool::new(false));
        let query_started = Arc::new(Notify::new());
        let (c2, rt2, mt2, bn2, qs2) =
            (Arc::clone(&conns), Arc::clone(&round_trips), Arc::clone(&missing_table), Arc::clone(&block_next), Arc::clone(&query_started));
        let task = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let (c, rt, mt, bn, qs) = (Arc::clone(&c2), Arc::clone(&rt2), Arc::clone(&mt2), Arc::clone(&bn2), Arc::clone(&qs2));
                tokio::spawn(async move {
                    let mut hdr = [0u8; 8];
                    if s.read_exact(&mut hdr).await.is_err() {
                        return;
                    }
                    let code = u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
                    if code == 80877102 {
                        let mut rest = [0u8; 8];
                        let _ = s.read_exact(&mut rest).await;
                        return;
                    }
                    let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
                    if len > 8 {
                        let mut rest = vec![0u8; len - 8];
                        let _ = s.read_exact(&mut rest).await;
                    }
                    c.fetch_add(1, Ordering::SeqCst);
                    write_frame(&mut s, b'R', &0i32.to_be_bytes()).await;
                    write_frame(&mut s, b'K', &[0, 0, 0, 7, 0, 0, 0, 9]).await;
                    write_frame(&mut s, b'Z', b"I").await;
                    let mut tx = b'I';
                    let mut pending_sqls: Vec<String> = Vec::new();
                    while let Some((tag, body)) = read_one_msg(&mut s).await {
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
                                let name_end = body.iter().position(|&b| b == 0).unwrap_or(0);
                                let sql = cstr(&body[name_end + 1..]).to_owned();
                                pending_sqls.push(sql);
                            }
                            b'B' | b'E' => {}
                            b'S' => {
                                rt.fetch_add(1, Ordering::SeqCst);
                                let sqls = std::mem::take(&mut pending_sqls);
                                if bn.swap(false, Ordering::SeqCst) {
                                    qs.notify_waiters();
                                    let mut discard = [0u8; 64];
                                    let _ = s.read(&mut discard).await;
                                    return;
                                }
                                for sql in &sqls {
                                    write_frame(&mut s, b'1', &[]).await;
                                    write_frame(&mut s, b'2', &[]).await;
                                    if sql.contains("pg_namespace n WHERE n.nspname !~") {
                                        write_row(&mut s, &[Some(b"public"), Some(b""), Some(b"t")]).await;
                                    } else if sql.contains("current_database") {
                                        write_row(&mut s, &[Some(b"shop")]).await;
                                    } else if sql.contains("c.reltuples") && !mt.load(Ordering::SeqCst) {
                                        write_row(&mut s, &[Some(b"42"), Some(b"r"), Some(b"10"), Some(b""), Some(b"t")]).await;
                                    } else if sql.contains("AND con.conrelid = $1::bigint::oid") {
                                        for i in 0..=MAX_TABLE_INDEXES {
                                            let name = format!("fk_{i}");
                                            write_row(
                                                &mut s,
                                                &[
                                                    Some(name.as_bytes()),
                                                    Some(b"public"),
                                                    Some(b"items"),
                                                    Some(b"{ref_id}"),
                                                    Some(b"public"),
                                                    Some(b"other"),
                                                    Some(b"{id}"),
                                                    Some(b"a"),
                                                    Some(b"a"),
                                                    Some(b"t"),
                                                ],
                                            )
                                            .await;
                                        }
                                    } else if sql.contains("a.attgenerated::text") {
                                        write_row(
                                            &mut s,
                                            &[
                                                Some(b"vcol"),
                                                Some(b"integer"),
                                                Some(b"t"),
                                                Some(b"(a + 1)"),
                                                Some(b"t"),
                                                Some(b""),
                                                Some(b"1"),
                                                Some(b""),
                                                Some(b"v"),
                                            ],
                                        )
                                        .await;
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
        Self { addr, conns, round_trips, missing_table, block_next, query_started, task }
    }
}

fn pg_draft(port: u16) -> crate::Draft {
    let mut d = draft("cat-fake");
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "app".to_owned();
    d.settings.database = "shop".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.auth = Some(Auth::None);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

#[tokio::test]
async fn describe_round_trips_refusal_reuse_and_invalidation() {
    let pg = FakeCatalogPg::start().await;
    let f = Fixture::new().await;
    let saved = f.save(pg_draft(pg.addr.port()), "").await.unwrap();

    // 1. Successful DescribeTable takes at most 8 round trips.
    pg.round_trips.store(0, Ordering::SeqCst);
    let desc = f.db.describe_table(&saved.id, "", "", "public", "items").await.unwrap();
    assert_eq!(desc.estimated_rows, 10);
    assert_eq!(desc.columns.len(), 1);
    assert_eq!(desc.columns[0].generated, "virtual");
    assert!(!desc.columns[0].has_default);
    assert_eq!(desc.foreign_keys.len(), MAX_TABLE_INDEXES);
    assert!(desc.warnings.iter().any(|w| w.code == WARN_TRUNCATED), "outgoing FK overflow must emit truncated warning");
    let trips = pg.round_trips.load(Ordering::SeqCst);
    assert!(trips <= 8, "DescribeTable took {trips} round trips (limit 8)");
    assert_eq!(pg.conns.load(Ordering::SeqCst), 1);

    // 2. Server-side refusal (NotFound) rolls back and returns the healthy pooled connection.
    pg.missing_table.store(true, Ordering::SeqCst);
    let err = f.db.describe_table(&saved.id, "", "", "public", "missing").await.unwrap_err();
    assert_eq!(err.code(), Code::NotFound);
    assert_eq!(pg.conns.load(Ordering::SeqCst), 1, "NotFound must not drop a healthy pooled connection");

    pg.missing_table.store(false, Ordering::SeqCst);
    let _ = f.db.list_schemas(&saved.id, "", "", false).await.unwrap();
    assert_eq!(pg.conns.load(Ordering::SeqCst), 1, "next call must reuse the returned connection");

    // 3. Stale in-flight read started before invalidation does not store.
    let db_hook = Arc::clone(&f.db);
    let cid = saved.id.clone();
    f.db.catalog.set_after_get(move || db_hook.catalog.invalidate(&cid, "", "", true));
    let _ = f.db.list_schemas(&saved.id, "", "", false).await.unwrap();
    let key = CatalogKey::new(&saved.id, "", "");
    assert!(f
        .db
        .catalog
        .read(&key, 1, saved.updated_at.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64, |e| e.schemas.clone())
        .is_none());

    // 4. Hidden schema is refused even when cached.
    let ep = f.db.catalog.epoch(&saved.id);
    f.db.catalog.store(CatalogKey::new(&saved.id, "", "secret"), 1, 0, ep, 64, |e, _| {
        e.schemas = Some(Arc::new(SchemaList::default()));
        e.objects = Some(Arc::new(ObjectList {
            schema: Ident { name: "secret".to_owned(), display: "secret".to_owned() },
            objects: Vec::new(),
            warnings: Vec::new(),
        }));
        true
    });
    let mut filtered = pg_draft(pg.addr.port());
    filtered.id = saved.id.clone();
    filtered.settings.schema_filter = vec!["public".to_owned()];
    let _ = f.save(filtered, "").await.unwrap();
    let hidden = f.db.list_objects(&saved.id, "", "", "secret").await.unwrap_err();
    assert_eq!(hidden.code(), Code::NotFound);

    // 5. Vault lock ends an in-flight read with FailedPrecondition.
    pg.block_next.store(true, Ordering::SeqCst);
    let db_c = Arc::clone(&f.db);
    let id_c = saved.id.clone();
    let inflight = tokio::spawn(async move { db_c.list_schemas(&id_c, "", "", true).await });
    pg.query_started.notified().await;
    f.vault.lock();
    let locked_err = inflight.await.unwrap().unwrap_err();
    assert_eq!(locked_err.code(), Code::FailedPrecondition);

    f.db.close().await;
}
