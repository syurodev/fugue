//! Dedicated rule tests (Rules 1–7, 10, 11) where each test fails if its guard is removed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{code, draft, Fixture};
use crate::{
    warning_reasons_of, Auth, Draft, RunInput, SaveMode, SslChoice, SslMode, CANCEL_STOP_WAIT, MAX_SESSIONS_PER_CONNECTION, MAX_SQL_BYTES,
    MAX_STATEMENTS, SESSION_IDLE_TIMEOUT,
};

fn pg_draft(name: &str, port: u16, label: &str) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.env_label = label.to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn run_in(session_id: &str, ws: &str, sql: &str, ack: bool) -> RunInput {
    RunInput {
        session_id: session_id.to_owned(),
        workspace_id: ws.to_owned(),
        sql: sql.to_owned(),
        page_rows: 0,
        acknowledged_warning: ack,
    }
}

#[tokio::test]
async fn rule1_workspace_vault_visibility_and_close_unknown() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Rows {
        cols: vec![ExtCol { name: "x".to_owned(), oid: 23 }],
        rows: vec![vec![Some(b"1".to_vec())]],
        notices: Vec::new(),
        tag: "SELECT 1".to_owned(),
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r1", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // Closing an unknown session succeeds.
    f.db.close_session("does-not-exist", "").await.unwrap();
    // Another workspace sees session_not_found.
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "ws-other", "SELECT 1", false)).await), Code::DatabaseSessionNotFound);
    assert_eq!(code(f.db.cancel_query(&sess.session_id, "ws-other").await), Code::DatabaseSessionNotFound);

    // Deleting the connection hides it -> session_not_found (and closes session).
    f.db.delete(c.id.clone(), String::new()).await.unwrap();
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "", "SELECT 1", false)).await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}

#[tokio::test]
async fn rule2_idle_lock_save_delete_close_and_opening_cancel() {
    let started = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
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
    let c = f.save(pg_draft("r2", pg.addr.port(), "dev"), "").await.unwrap();

    // Closing while running sends CancelRequest before socket drop.
    let s1 = f.db.open_session(&c.id, "", "").await.unwrap();
    let (db_c, sid) = (Arc::clone(&f.db), s1.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "", "SLEEP", false)).await });
    started.notified().await;
    f.db.close_session(&s1.session_id, "").await.unwrap();
    let _ = q.await.unwrap();
    assert!(!pg.cancels().is_empty(), "closing a running session must send CancelRequest");

    // Idle session closes after 30 min on injected clock, but a running session is not idle.
    let s2 = f.db.open_session(&c.id, "", "").await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    tokio::time::pause();
    f.clock.advance(SESSION_IDLE_TIMEOUT + Duration::from_secs(1));
    tokio::time::advance(Duration::from_secs(15)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(code(f.db.run_query(run_in(&s2.session_id, "", "SELECT 1", false)).await), Code::DatabaseSessionNotFound);
    tokio::time::resume();

    // Vault lock closes all sessions immediately.
    let s3 = f.db.open_session(&c.id, "", "").await.unwrap();
    assert_eq!(f.db.sessions.live_count(), 1);
    f.vault.lock();
    assert_eq!(f.db.sessions.live_count(), 0);
    assert_eq!(code(f.db.run_query(run_in(&s3.session_id, "", "SELECT 1", false)).await), Code::FailedPrecondition);

    // Wait for database close to reap tasks.
    f.db.close().await;
    assert_eq!(f.db.sessions.live_count(), 0);
}

#[tokio::test]
async fn rule3_lost_connection_never_retries_and_closes_session() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::DropSocket)).await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r3", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();
    let out = f.db.run_query(run_in(&sess.session_id, "", "SELECT 1", false)).await.unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::DatabaseUnreachable);
    assert_eq!(pg.queries().len(), 1, "statement must never run twice");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "", "SELECT 1", false)).await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}

#[tokio::test]
async fn rule4_cancel_query_and_dropped_caller_stop_whole_run() {
    let started = Arc::new(Notify::new());
    let cancel_seen = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
        cancel_seen: Some(Arc::clone(&cancel_seen)),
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
    let c = f.save(pg_draft("r4", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // Idle CancelQuery returns false.
    assert!(!f.db.cancel_query(&sess.session_id, "").await.unwrap());

    // CancelQuery stops running statement and never starts the second.
    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "", "SLEEP; SELECT 2", false)).await });
    started.notified().await;
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    let out = q.await.unwrap().unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    assert_eq!(pg.queries().len(), 1, "second statement must not run after cancel");

    // Dropping caller future also cancels and stops later statements.
    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "", "SLEEP; SELECT 3", false)).await });
    started.notified().await;
    let wait_cancel = cancel_seen.notified();
    tokio::pin!(wait_cancel);
    wait_cancel.as_mut().enable();
    q.abort();
    let _ = q.await;
    tokio::time::timeout(Duration::from_secs(5), wait_cancel).await.unwrap();
    assert_eq!(pg.cancels().len(), 2);
    assert_eq!(pg.queries().len(), 2);
    f.db.close().await;
}

#[tokio::test]
async fn rule5_waits_for_cancel_eof_and_drops_on_30s_timeout() {
    let started = Arc::new(Notify::new());
    let closed = Arc::new(AtomicBool::new(false));
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
        cancel_hold: Duration::from_millis(120),
        cancel_closed: Some(Arc::clone(&closed)),
        ..ExtConfig::new(|sql| {
            if sql.starts_with("HANG") {
                ExtAction::HangForever
            } else if sql.starts_with("SLEEP") {
                ExtAction::WaitCancel
            } else {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() }
            }
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r5", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "", "SLEEP", false)).await });
    started.notified().await;
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    let _ = q.await.unwrap().unwrap();
    assert!(closed.load(Ordering::SeqCst), "run must not finish until server closes cancel connection");

    // 30s post-cancel timeout drops session when server ignores CancelRequest.
    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "", "HANG", false)).await });
    started.notified().await;
    tokio::time::pause();
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    tokio::time::advance(CANCEL_STOP_WAIT + Duration::from_secs(1)).await;
    let out = q.await.unwrap().unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "", "SELECT 1", false)).await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}

#[tokio::test]
async fn rule6_concurrent_run_returns_session_busy() {
    let started = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig { query_started: Some(Arc::clone(&started)), ..ExtConfig::new(|_| ExtAction::WaitCancel) }).await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r6", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "", "WAIT", false)).await });
    started.notified().await;
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "", "SELECT 1", false)).await), Code::DatabaseSessionBusy);
    f.db.cancel_query(&sess.session_id, "").await.unwrap();
    let _ = q.await.unwrap();
    f.db.close().await;
}

#[tokio::test]
async fn rule7_prod_warning_order_and_mid_run_untrusted_recheck() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("SET") {
            ExtAction::SetParam { name: "standard_conforming_strings".to_owned(), value: "off".to_owned() }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() }
        }
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r7", pg.addr.port(), "prod"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let err = f.db.run_query(run_in(&sess.session_id, "", "DELETE FROM t; CREATE TABLE x (a int); BOGUS", false)).await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseWarningRequired);
    assert_eq!(warning_reasons_of(&err).unwrap(), &["write", "ddl", "unknown", "no_where"]);
    assert!(pg.queries().is_empty(), "nothing may run before warning is acknowledged");

    // SET turns standard_conforming_strings off -> next SELECT becomes mutating and stops the run.
    let out = f.db.run_query(run_in(&sess.session_id, "", "SET standard_conforming_strings = off; SELECT 1", false)).await.unwrap();
    assert_eq!(out.results.len(), 2);
    assert!(out.results[0].error.is_none());
    assert_eq!(out.results[1].error.as_ref().unwrap().error_code, Code::DatabaseWarningRequired);
    assert_eq!(pg.queries().len(), 1, "SELECT 1 must not execute after session becomes untrusted");
    f.db.close().await;
}

#[tokio::test]
async fn rule10_and_rule11_session_sql_statement_and_24mb_response_bounds() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("BIG") {
            ExtAction::ManyRows { oid: 25, count: 450, cell_len: 64 * 1024, fill: b'm' }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() }
        }
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r10", pg.addr.port(), "dev"), "").await.unwrap();

    let mut sessions = Vec::new();
    for _ in 0..MAX_SESSIONS_PER_CONNECTION {
        sessions.push(f.db.open_session(&c.id, "", "").await.unwrap());
    }
    assert_eq!(code(f.db.open_session(&c.id, "", "").await), Code::DatabaseSessionLimit);

    let sid = &sessions[0].session_id;
    let huge_sql = format!("SELECT '{}'", "a".repeat(MAX_SQL_BYTES));
    assert_eq!(code(f.db.run_query(run_in(sid, "", &huge_sql, false)).await), Code::DatabaseSQLTooLarge);
    let many_sql = std::iter::repeat_n("SELECT 1", MAX_STATEMENTS + 1).collect::<Vec<_>>().join(";");
    assert_eq!(code(f.db.run_query(run_in(sid, "", &many_sql, false)).await), Code::DatabaseSQLTooLarge);

    // 450 × 64 KiB ≈ 28.8 MiB exceeds 24 MiB cap -> cut before reaching 24 MiB.
    let mut inp = run_in(sid, "", "BIG", false);
    inp.page_rows = 500;
    let out = f.db.run_query(inp).await.unwrap();
    assert!(out.results[0].cut);
    let total_text: usize = out.results[0].rows.iter().flat_map(|r| r.iter()).map(|v| v.text.len()).sum();
    assert!(total_text < 24 * 1024 * 1024);
    f.db.close().await;
}
