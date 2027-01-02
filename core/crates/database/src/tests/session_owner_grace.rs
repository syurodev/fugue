//! FUG-313 tests for the per-orphan grace timer, commit exception (`Commit` and `RunQuery`
//! `COMMIT`/`END`), 30-minute cap, and orphan generation guard.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::fake_pg_ext_portal::ExtFaults;
use super::{code, draft, Fixture};
use crate::{Auth, Draft, RunInput, SaveMode, SslChoice, SslMode, SESSION_IDLE_TIMEOUT, SESSION_ORPHAN_GRACE};

const WAIT: Duration = Duration::from_secs(5);
const HALF_GRACE: Duration = Duration::from_secs(15);

fn pg_draft(name: &str, port: u16) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "app".to_owned();
    d.settings.database = "app".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn run_in(session_id: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: session_id.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

fn tx_handler(sql: &str) -> ExtAction {
    if sql.eq_ignore_ascii_case("BEGIN") {
        ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
    } else if sql.eq_ignore_ascii_case("COMMIT") || sql.eq_ignore_ascii_case("END") {
        ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "COMMIT".to_owned() }
    } else if sql.eq_ignore_ascii_case("ROLLBACK") {
        ExtAction::WaitCancel
    } else {
        ExtAction::Rows {
            cols: vec![ExtCol { name: "v".to_owned(), oid: 23 }],
            rows: vec![vec![Some(b"1".to_vec())]],
            notices: Vec::new(),
            tag: "SELECT 1".to_owned(),
        }
    }
}

#[tokio::test]
async fn blocked_in_tx_fetch_page_and_rollback_terminate_after_grace_without_call() {
    // (a) Blocked in-transaction FetchPage terminates after grace with no further call.
    let qs = Arc::new(Notify::new());
    let cs = Arc::new(Notify::new());
    let ts = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&qs)),
        cancel_seen: Some(Arc::clone(&cs)),
        terminate_seen: Some(Arc::clone(&ts)),
        ..ExtConfig::new(|sql| {
            if sql.eq_ignore_ascii_case("BEGIN") {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
            } else {
                let rows = (1..=6).map(|i| vec![Some(i.to_string().into_bytes())]).collect();
                ExtAction::Portal {
                    cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
                    rows,
                    notices: Vec::new(),
                    tag: "SELECT 6".to_owned(),
                    error_at_row: None,
                    wait_cancel_at_row: Some(4),
                }
            }
        })
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("grace-fetch", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "owner-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 2)).await.unwrap();
    let first = tokio::time::timeout(WAIT, f.db.run_query(run_in(&sess.session_id, "SELECT i", 2))).await.unwrap().unwrap();
    let w_qs = qs.notified();
    let w_cs = cs.notified();
    let w_ts = ts.notified();
    tokio::pin!(w_qs);
    tokio::pin!(w_cs);
    tokio::pin!(w_ts);
    w_qs.as_mut().enable();
    w_cs.as_mut().enable();
    w_ts.as_mut().enable();

    let (db, sid, qid) = (Arc::clone(&f.db), sess.session_id.clone(), first.query_id.clone());
    let fetching = tokio::spawn(async move { db.fetch_page(&sid, "", &qid, 2).await });
    tokio::time::timeout(WAIT, w_qs).await.unwrap();

    f.db.connection_closed("owner-1");
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    tokio::time::timeout(WAIT, w_cs).await.unwrap();
    tokio::time::timeout(WAIT, w_ts).await.unwrap();
    let fetch_res = tokio::time::timeout(WAIT, fetching).await.unwrap().unwrap();
    assert!(fetch_res.is_err() || fetch_res.as_ref().is_ok_and(|r| r.error.is_some()));
    assert_eq!(f.db.sessions.live_count(), 0);
    tokio::time::timeout(WAIT, f.db.close()).await.unwrap();

    // (b) Blocked Rollback cancels and terminates after grace with no further call.
    let qs_r = Arc::new(Notify::new());
    let cs_r = Arc::new(Notify::new());
    let ts_r = Arc::new(Notify::new());
    let pg_r = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&qs_r)),
        cancel_seen: Some(Arc::clone(&cs_r)),
        terminate_seen: Some(Arc::clone(&ts_r)),
        ..ExtConfig::new(tx_handler)
    })
    .await;
    let f_r = Fixture::new().await;
    let conn_r = f_r.save(pg_draft("grace-rollback", pg_r.addr.port()), "").await.unwrap();
    let sess_r = f_r.db.open_session_owned(&conn_r.id, "", "", "owner-r").await.unwrap();
    f_r.db.run_query(run_in(&sess_r.session_id, "BEGIN", 0)).await.unwrap();

    let wr_qs = qs_r.notified();
    let wr_cs = cs_r.notified();
    let wr_ts = ts_r.notified();
    tokio::pin!(wr_qs);
    tokio::pin!(wr_cs);
    tokio::pin!(wr_ts);
    wr_qs.as_mut().enable();
    wr_cs.as_mut().enable();
    wr_ts.as_mut().enable();

    let (db_r, sid_r) = (Arc::clone(&f_r.db), sess_r.session_id.clone());
    let rolling = tokio::spawn(async move { db_r.rollback(&sid_r, "").await });
    tokio::time::timeout(WAIT, wr_qs).await.unwrap();

    f_r.db.connection_closed("owner-r");
    f_r.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    tokio::time::timeout(WAIT, wr_cs).await.unwrap();
    tokio::time::timeout(WAIT, wr_ts).await.unwrap();
    assert!(tokio::time::timeout(WAIT, rolling).await.unwrap().unwrap().is_err());
    assert_eq!(f_r.db.sessions.live_count(), 0);
    tokio::time::timeout(WAIT, f_r.db.close()).await.unwrap();
}

#[tokio::test]
async fn blocked_commit_survives_grace_is_reclaimable_and_succeeds() {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { pause_before_execute: Some((2, Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(tx_handler)
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("grace-commit-reclaim", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "owner-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 0)).await.unwrap();

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let committing = tokio::spawn(async move { db.commit(&sid, "").await });
    tokio::time::timeout(WAIT, wait_p).await.unwrap();

    f.db.connection_closed("owner-1");
    f.clock.advance(SESSION_ORPHAN_GRACE * 2);
    // Let the orphan timer poll at least twice past the 30s grace.
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(f.db.sessions.live_count(), 1, "committing session must survive 30s grace");
    assert!(pg.cancels().is_empty(), "COMMIT must not be canceled at 30s grace");

    f.db.reclaim_session(&sess.session_id, "", "owner-2").await;
    release.notify_waiters();
    let tx = tokio::time::timeout(WAIT, committing).await.unwrap().unwrap().unwrap();
    assert!(!tx.open && !tx.failed && !tx.running);
    assert!(f.db.transaction_state(&sess.session_id, "").await.is_ok(), "reclaimed session must stay alive");
    f.db.close().await;
}

#[tokio::test]
async fn blocked_commit_unreclaimed_closes_when_done_and_cancels_at_30_min() {
    // (a) Unreclaimed commit past 30s closes immediately once it finishes.
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let ts = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        terminate_seen: Some(Arc::clone(&ts)),
        faults: ExtFaults { pause_before_execute: Some((2, Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(tx_handler)
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("grace-commit-done", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "owner-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 0)).await.unwrap();

    let wait_p = paused.notified();
    let wait_t = ts.notified();
    tokio::pin!(wait_p);
    tokio::pin!(wait_t);
    wait_p.as_mut().enable();
    wait_t.as_mut().enable();
    let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let committing = tokio::spawn(async move { db.commit(&sid, "").await });
    tokio::time::timeout(WAIT, wait_p).await.unwrap();

    f.db.connection_closed("owner-1");
    f.clock.advance(SESSION_ORPHAN_GRACE * 2);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(f.db.sessions.live_count(), 1);
    release.notify_waiters();

    let tx = tokio::time::timeout(WAIT, committing).await.unwrap().unwrap().unwrap();
    assert!(!tx.open);
    tokio::time::timeout(WAIT, wait_t).await.unwrap();
    assert_eq!(f.db.sessions.live_count(), 0);
    f.db.close().await;

    // (b) Commit still blocked at 30 minutes (SESSION_IDLE_TIMEOUT) is canceled and terminated.
    let qs_b = Arc::new(Notify::new());
    let cs_b = Arc::new(Notify::new());
    let ts_b = Arc::new(Notify::new());
    let pg_b = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&qs_b)),
        cancel_seen: Some(Arc::clone(&cs_b)),
        terminate_seen: Some(Arc::clone(&ts_b)),
        ..ExtConfig::new(|sql| if sql.eq_ignore_ascii_case("COMMIT") { ExtAction::WaitCancel } else { tx_handler(sql) })
    })
    .await;
    let f_b = Fixture::new().await;
    let conn_b = f_b.save(pg_draft("grace-commit-cap", pg_b.addr.port()), "").await.unwrap();
    let sess_b = f_b.db.open_session_owned(&conn_b.id, "", "", "owner-b").await.unwrap();
    f_b.db.run_query(run_in(&sess_b.session_id, "BEGIN", 0)).await.unwrap();

    let wb_q = qs_b.notified();
    let wb_c = cs_b.notified();
    let wb_t = ts_b.notified();
    tokio::pin!(wb_q);
    tokio::pin!(wb_c);
    tokio::pin!(wb_t);
    wb_q.as_mut().enable();
    wb_c.as_mut().enable();
    wb_t.as_mut().enable();
    let (db_b, sid_b) = (Arc::clone(&f_b.db), sess_b.session_id.clone());
    let committing_b = tokio::spawn(async move { db_b.commit(&sid_b, "").await });
    tokio::time::timeout(WAIT, wb_q).await.unwrap();

    f_b.db.connection_closed("owner-b");
    f_b.clock.advance(SESSION_IDLE_TIMEOUT + Duration::from_secs(1));
    tokio::time::timeout(WAIT, wb_c).await.unwrap();
    tokio::time::timeout(WAIT, wb_t).await.unwrap();
    assert!(tokio::time::timeout(WAIT, committing_b).await.unwrap().unwrap().is_err());
    assert_eq!(f_b.db.sessions.live_count(), 0);
    tokio::time::timeout(WAIT, f_b.db.close()).await.unwrap();
}

#[tokio::test]
async fn run_query_commit_and_end_survive_disconnect_without_running_following_statements() {
    for sql in ["COMMIT; SELECT 1", "END; SELECT 1"] {
        let paused = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let ts = Arc::new(Notify::new());
        let pg = FakePgExt::start(ExtConfig {
            terminate_seen: Some(Arc::clone(&ts)),
            faults: ExtFaults { pause_before_execute: Some((2, Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
            ..ExtConfig::new(tx_handler)
        })
        .await;
        let f = Fixture::new().await;
        let conn = f.save(pg_draft("grace-run-commit", pg.addr.port()), "").await.unwrap();
        let sess = f.db.open_session_owned(&conn.id, "", "", "owner-1").await.unwrap();
        f.db.run_query(run_in(&sess.session_id, "BEGIN", 0)).await.unwrap();

        let wait_p = paused.notified();
        let wait_t = ts.notified();
        tokio::pin!(wait_p);
        tokio::pin!(wait_t);
        wait_p.as_mut().enable();
        wait_t.as_mut().enable();
        let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
        let owned = sql.to_owned();
        let running = tokio::spawn(async move { db.run_query(run_in(&sid, &owned, 0)).await });
        tokio::time::timeout(WAIT, wait_p).await.unwrap();

        f.db.connection_closed("owner-1");
        f.clock.advance(SESSION_ORPHAN_GRACE * 2);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(pg.cancels().is_empty(), "{sql}: must not cancel COMMIT/END");
        release.notify_waiters();

        let out = tokio::time::timeout(WAIT, running).await.unwrap().unwrap().unwrap();
        assert_eq!(out.results.len(), 2, "{sql}");
        assert!(out.results[0].error.is_none(), "{sql}: commit must succeed");
        assert_eq!(out.results[1].error.as_ref().unwrap().error_code, Code::Canceled, "{sql}: next stmt must not run");
        assert!(!pg.queries().iter().any(|q| q.contains("SELECT 1")), "{sql}: SELECT 1 must never reach server");
        tokio::time::timeout(WAIT, wait_t).await.unwrap();
        f.db.close().await;
    }
}

#[tokio::test]
async fn reclaim_and_second_disconnect_ignores_old_timer() {
    let ts = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig { terminate_seen: Some(Arc::clone(&ts)), ..ExtConfig::new(tx_handler) }).await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("grace-second-timer", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "owner-1").await.unwrap();

    // T=0: disconnect owner-1 (deadline T=30s).
    f.db.connection_closed("owner-1");
    f.clock.advance(HALF_GRACE); // T=15s
    f.db.reclaim_session(&sess.session_id, "", "owner-2").await;

    // T=15s: disconnect owner-2 (new deadline T=45s).
    f.db.connection_closed("owner-2");
    f.clock.advance(Duration::from_secs(20)); // T=35s: past old T=30s, inside new T=45s.
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(f.db.sessions.live_count(), 1, "old timer must not close session early");
    assert!(!pg.obs.lock().unwrap().saw_terminate);

    let wait_t = ts.notified();
    tokio::pin!(wait_t);
    wait_t.as_mut().enable();
    f.clock.advance(HALF_GRACE); // T=50s: past new T=45s deadline.
    tokio::time::timeout(WAIT, wait_t).await.unwrap();
    assert_eq!(code(f.db.transaction_state(&sess.session_id, "").await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}
