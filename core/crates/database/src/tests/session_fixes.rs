//! Regression tests for CodeRabbitAI review fixes on PR #779.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{code, draft, Fixture};
use crate::pg::value::{encode_cell, MAX_CELL_BYTES};
use crate::pg::CANCEL_TIMEOUT;
use crate::{Auth, Draft, RunInput, SaveMode, SslChoice, SslMode, MAX_SESSIONS_PER_CONNECTION};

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

fn run_in(session_id: &str, sql: &str) -> RunInput {
    RunInput {
        session_id: session_id.to_owned(),
        workspace_id: String::new(),
        sql: sql.to_owned(),
        page_rows: 0,
        acknowledged_warning: false,
    }
}

#[test]
fn lossy_utf8_expansion_clamps_to_max_cell_bytes() {
    let raw = vec![0xe9u8; MAX_CELL_BYTES];
    let cell = encode_cell(25, &raw, raw.len());
    assert!(cell.text.len() <= MAX_CELL_BYTES, "got {} bytes", cell.text.len());
    assert!(cell.truncated);
    assert_eq!(cell.length, i64::try_from(MAX_CELL_BYTES).unwrap());
}

#[tokio::test]
async fn single_row_over_page_budget_is_cut_without_desync() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("WIDE") {
            let cols: Vec<ExtCol> = (0..300).map(|i| ExtCol { name: format!("c{i}"), oid: 25 }).collect();
            let cell = vec![b'x'; MAX_CELL_BYTES];
            let row: Vec<Option<Vec<u8>>> = (0..300).map(|_| Some(cell.clone())).collect();
            ExtAction::Rows { cols, rows: vec![row], notices: Vec::new(), tag: "SELECT 1".to_owned() }
        } else {
            ExtAction::Rows {
                cols: vec![ExtCol { name: "ok".to_owned(), oid: 23 }],
                rows: vec![vec![Some(b"7".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("wide-page", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "WIDE")).await.unwrap();
    assert!(out.results[0].error.is_none());
    assert!(out.results[0].rows.is_empty(), "oversized row must not be appended");
    assert!(out.results[0].cut, "oversized row must set cut");

    let next = f.db.run_query(run_in(&sess.session_id, "SELECT 7")).await.unwrap();
    assert!(next.results[0].error.is_none());
    assert_eq!(next.results[0].rows[0][0].int_value, 7);
    f.db.close().await;
}

#[tokio::test]
async fn reservation_drop_after_vault_lock_does_not_decrement_new_epoch() {
    let f = Fixture::new().await;
    let res_a = f.db.sessions.reserve("conn-1").unwrap();
    f.db.sessions.on_vault_lock();
    let res_b = f.db.sessions.reserve("conn-1").unwrap();
    drop(res_a);

    let mut held = vec![res_b];
    for _ in 1..MAX_SESSIONS_PER_CONNECTION {
        held.push(f.db.sessions.reserve("conn-1").unwrap());
    }
    assert_eq!(code(f.db.sessions.reserve("conn-1")), Code::DatabaseSessionLimit);
    drop(held);
    f.db.close().await;
}

#[tokio::test]
async fn timed_out_cancel_closes_session() {
    let started = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
        cancel_hold: CANCEL_TIMEOUT + Duration::from_secs(10),
        ..ExtConfig::new(|sql| {
            if sql.starts_with("SLEEP") {
                ExtAction::WaitCancel
            } else {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() }
            }
        })
    })
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("cancel-timeout", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "SLEEP")).await });
    started.notified().await;

    tokio::time::pause();
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    tokio::time::advance(CANCEL_TIMEOUT + Duration::from_secs(1)).await;
    let out = q.await.unwrap().unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    tokio::time::resume();

    // Give the actor task a moment to finish tearing down.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while f.db.sessions.live_count() > 0 && tokio::time::Instant::now() < deadline {
        tokio::task::yield_now().await;
    }
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "SELECT 1")).await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}
