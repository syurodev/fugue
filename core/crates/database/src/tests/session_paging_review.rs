//! Regression tests for PR #780 (FUG-672 part 3b) review items 1–9.
//! Written before applying fixes so each test fails on commit `cdd1d6e2`.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::fake_pg_ext_portal::ExtFaults;
use super::{code, draft, Fixture};
use crate::{Auth, Draft, RunInput, SaveMode, SslChoice, SslMode, CURSOR_IDLE_TIMEOUT, MAX_SESSION_CELL_BYTES};

fn pg_draft(name: &str, port: u16) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.env_label = "dev".to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn run_in(session_id: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: session_id.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

fn seq_rows(n: usize) -> Vec<Vec<Option<Vec<u8>>>> {
    (1..=n).map(|i| vec![Some(i.to_string().into_bytes())]).collect()
}

#[tokio::test]
async fn review1_commit_error_at_cursor_close_is_reported() {
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { close_error: Some(("23503".to_owned(), "deferred fk".to_owned())), ..Default::default() },
        ..ExtConfig::new(|sql| {
            if sql.starts_with("BEGIN") || sql.starts_with("COMMIT") || sql.starts_with("ROLLBACK") {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: sql.to_owned() }
            } else {
                ExtAction::Portal {
                    cols: vec![ExtCol { name: "pid".to_owned(), oid: 23 }],
                    rows: seq_rows(2),
                    notices: Vec::new(),
                    tag: "SELECT 2".to_owned(),
                    error_at_row: None,
                    wait_cancel_at_row: None,
                }
            }
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev1", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // Single-page cursor close error must appear in result.error.
    let out = f.db.run_query(run_in(&sess.session_id, "SELECT ins()", 10)).await.unwrap();
    let err = out.results[0].error.as_ref().unwrap();
    assert_eq!(err.error_code, Code::DatabaseQueryFailed);
    assert_eq!(err.sql_state, "23503");

    // Commit closing an open cursor with a close error must fail with database.query_failed.
    let cur = f.db.run_query(run_in(&sess.session_id, "SELECT ins()", 1)).await.unwrap();
    assert!(cur.results[0].has_more);
    assert_eq!(code(f.db.commit(&sess.session_id, "").await), Code::DatabaseQueryFailed);
    f.db.close().await;
}

#[tokio::test]
async fn review2_cancel_between_batches_returns_canceled_not_partial() {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { pause_before_execute: Some((2, Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(|_| ExtAction::Portal {
            cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
            rows: seq_rows(5000),
            notices: Vec::new(),
            tag: "SELECT 5000".to_owned(),
            error_at_row: None,
            wait_cancel_at_row: None,
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev2", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "SELECT i", 5000)).await });
    tokio::time::timeout(Duration::from_secs(5), wait_p).await.unwrap();
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    release.notify_waiters();
    let out = q.await.unwrap().unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    assert!(!out.results[0].has_more);
    f.db.close().await;
}

#[tokio::test]
async fn review3_hung_close_cursor_reacts_to_close_lock_and_deadline() {
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { hang_on_close: true, ..Default::default() },
        ..ExtConfig::new(|_| ExtAction::Portal {
            cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
            rows: seq_rows(5),
            notices: Vec::new(),
            tag: "SELECT 5".to_owned(),
            error_at_row: None,
            wait_cancel_at_row: None,
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev3", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert!(out.results[0].has_more);
    // Idle cursor expires on injected clock, tries Close+Sync (which hangs), and must exit promptly.
    // The advance only hurries the actor's poll timer; the server seeing Close is what is awaited.
    f.clock.advance(CURSOR_IDLE_TIMEOUT + Duration::from_secs(1));
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(15)).await;
    tokio::time::resume();
    tokio::time::timeout(Duration::from_secs(30), async {
        while pg.obs.lock().unwrap().close_count == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), f.db.close_session(&sess.session_id, "")).await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(2), f.db.close()).await.unwrap();
}

#[tokio::test]
async fn review4_rows_not_reordered_at_page_byte_limit() {
    let big = vec![b'x'; 70_000];
    let rows: Vec<Vec<Option<Vec<u8>>>> = (1..=700)
        .map(|g| {
            let txt = if g % 2 == 1 { big.clone() } else { b"y".to_vec() };
            vec![Some(g.to_string().into_bytes()), Some(txt)]
        })
        .collect();
    let pg = FakePgExt::start(ExtConfig::new(move |_| ExtAction::Portal {
        cols: vec![ExtCol { name: "g".to_owned(), oid: 23 }, ExtCol { name: "t".to_owned(), oid: 25 }],
        rows: rows.clone(),
        notices: Vec::new(),
        tag: "SELECT 700".to_owned(),
        error_at_row: None,
        wait_cancel_at_row: None,
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev4", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT g, t", 5000)).await.unwrap();
    let mut got: Vec<i64> = out.results[0].rows.iter().map(|r| r[0].int_value).collect();
    let mut more = out.results[0].has_more;
    while more {
        let p = f.db.fetch_page(&sess.session_id, "", &out.query_id, 5000).await.unwrap();
        got.extend(p.rows.iter().map(|r| r[0].int_value));
        more = p.has_more;
    }
    let want: Vec<i64> = (1..=700).collect();
    assert_eq!(got, want, "rows must remain strictly in order across page boundaries");
    f.db.close().await;
}

#[tokio::test]
async fn review5_wide_tiny_rows_batch_adaptively_under_100_executes() {
    let cols: Vec<ExtCol> = (0..300).map(|i| ExtCol { name: format!("c{i}"), oid: 25 }).collect();
    let one_row: Vec<Option<Vec<u8>>> = (0..300).map(|_| Some(b"a".to_vec())).collect();
    let rows: Vec<Vec<Option<Vec<u8>>>> = (0..5000).map(|_| one_row.clone()).collect();
    let pg = FakePgExt::start(ExtConfig::new(move |_| ExtAction::Portal {
        cols: cols.clone(),
        rows: rows.clone(),
        notices: Vec::new(),
        tag: "SELECT 5000".to_owned(),
        error_at_row: None,
        wait_cancel_at_row: None,
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev5", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT *", 5000)).await.unwrap();
    // 300 tiny cells * (1 + 24) + 16 = 7516 bytes/row -> 16 MiB page holds 2232 rows.
    assert!(out.results[0].rows.len() >= 2000 && out.results[0].has_more);
    let execs = pg.obs.lock().unwrap().execute_limits.len();
    assert!(execs < 100, "expected < 100 Execute messages for 300-col tiny rows, got {execs}");
    f.db.close().await;
}

#[tokio::test]
async fn review6_server_oversending_rows_closes_session_as_protocol_error() {
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { ignore_max_rows: true, ..Default::default() },
        ..ExtConfig::new(|_| ExtAction::Portal {
            cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
            rows: seq_rows(200),
            notices: Vec::new(),
            tag: "SELECT 200".to_owned(),
            error_at_row: None,
            wait_cancel_at_row: None,
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev6", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 10)).await.unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::DatabaseUnreachable);
    tokio::time::timeout(Duration::from_secs(2), async {
        while f.db.sessions.live_count() > 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "SELECT 1", 10)).await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}

#[tokio::test]
async fn review7_large_page_keeps_newest_cells_within_64mb_session_budget() {
    let cell = vec![b'z'; 5_000_000];
    let rows: Vec<Vec<Option<Vec<u8>>>> = (0..100).map(|_| vec![Some(cell.clone())]).collect();
    let pg = FakePgExt::start(ExtConfig::new(move |_| ExtAction::Portal {
        cols: vec![ExtCol { name: "big".to_owned(), oid: 25 }],
        rows: rows.clone(),
        notices: Vec::new(),
        tag: "SELECT 100".to_owned(),
        error_at_row: None,
        wait_cancel_at_row: None,
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev7", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT big", 100)).await.unwrap();
    let count = out.results[0].rows.len() as u64;
    assert_eq!(count, 100);
    // 100 × 5 MB = 500 MB (> 256 MiB service budget). Newest 12 rows (88..100 = 60 MB) must be
    // readable, oldest evicted, and total session usage capped at 64 MiB.
    for row in (count - 12)..count {
        let got = f.db.fetch_cell(&sess.session_id, "", &out.query_id, 0, row, 0).await;
        assert!(got.is_ok(), "newest row {row} must remain readable");
    }
    assert_eq!(code(f.db.fetch_cell(&sess.session_id, "", &out.query_id, 0, 0, 0).await), Code::DatabaseCursorExpired);
    assert!(f.db.sessions.cell_budget.in_use() <= MAX_SESSION_CELL_BYTES);
    f.db.close().await;
}

#[tokio::test]
async fn review8_portal_over_budget_cols_still_executes_and_drains() {
    let wide_col = "w".repeat(4000);
    let pg = FakePgExt::start(ExtConfig::new(move |sql| {
        if sql.starts_with("SELECT 2") {
            ExtAction::Portal {
                cols: (0..200).map(|i| ExtCol { name: format!("{i}_{wide_col}"), oid: 25 }).collect(),
                rows: vec![vec![Some(b"ok".to_vec()); 200]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: None,
            }
        } else {
            ExtAction::Rows {
                cols: (0..200).map(|i| ExtCol { name: format!("{i}_{wide_col}"), oid: 25 }).collect(),
                rows: Vec::new(),
                notices: Vec::new(),
                tag: "SELECT 0".to_owned(),
            }
        }
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev8", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // 30 statements × ~805 KiB cols ≈ 24.15 MiB (< 24.9 MiB cap), so stmt 31 enters exec_portal
    // with !over_budget and trips !keep_cols on its own ~805 KiB column list.
    let mut parts: Vec<&str> = vec!["SELECT 0"; 30];
    parts.push("SELECT 2");
    let sql = parts.join(";");
    let out = f.db.run_query(run_in(&sess.session_id, &sql, 500)).await.unwrap();
    assert_eq!(out.results.len(), 31);
    assert!(out.results[30].cut);
    assert!(pg.queries().iter().any(|q| q.starts_with("SELECT 2")), "stmt 31 must still execute when !keep_cols");
    f.db.close().await;
}

#[tokio::test]
async fn review9_notices_returned_on_first_page_of_multipage_result() {
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { notice_on_first_batch: Some("hello notice".to_owned()), ..Default::default() },
        ..ExtConfig::new(|_| ExtAction::Portal {
            cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
            rows: seq_rows(10),
            notices: Vec::new(),
            tag: "SELECT 10".to_owned(),
            error_at_row: None,
            wait_cancel_at_row: None,
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("rev9", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert!(out.results[0].has_more);
    assert!(!out.results[0].notices.is_empty(), "first page must include notices raised during it");
    assert!(out.results[0].notices[0].contains("hello notice"));
    f.db.close().await;
}
