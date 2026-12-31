//! Tests for FUG-672 part 3b cursor rules (Rules 1–6). Each rule has a test that fails without
//! its guard.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{code, draft, Fixture};
use crate::{Auth, Draft, RunInput, SaveMode, SslChoice, SslMode, CURSOR_IDLE_TIMEOUT, SESSION_IDLE_TIMEOUT};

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

fn run_in(session_id: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: session_id.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

fn seq_rows(n: usize) -> Vec<Vec<Option<Vec<u8>>>> {
    (0..n).map(|i| vec![Some(i.to_string().into_bytes())]).collect()
}

#[tokio::test]
async fn rule1_last_read_keeps_portal_without_sync_and_close_preserves_tx() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("BEGIN") {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
        } else {
            ExtAction::Portal {
                cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
                rows: seq_rows(5),
                notices: Vec::new(),
                tag: "SELECT 5".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: None,
            }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("r1-portal", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    f.db.run_query(run_in(&sess.session_id, "BEGIN", 10)).await.unwrap();
    let syncs_before = pg.obs.lock().unwrap().sync_count;
    let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert!(out.results[0].has_more && !out.results[0].cut);
    assert_eq!(out.results[0].rows.len(), 2);
    {
        let obs = pg.obs.lock().unwrap();
        assert_eq!(obs.sync_count, syncs_before, "open portal must not send Sync");
        assert!(obs.saw_portal_suspended);
    }

    // Running another statement closes the portal with Close+Sync and preserves tx status 'T'.
    let closes_before = pg.obs.lock().unwrap().close_count;
    let _ = f.db.run_query(run_in(&sess.session_id, "SELECT i", 10)).await.unwrap();
    {
        let obs = pg.obs.lock().unwrap();
        assert_eq!(obs.close_count, closes_before + 2, "both portals must send Close");
        assert!(obs.tx_statuses_at_sync.iter().all(|&s| s == b'T'));
    }
    let tx = f.db.transaction_state(&sess.session_id, "").await.unwrap();
    assert!(tx.open && !tx.failed);
    f.db.close().await;
}

#[tokio::test]
async fn rule2_mutating_and_non_last_statements_do_not_keep_cursor() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Portal {
        cols: vec![ExtCol { name: "id".to_owned(), oid: 23 }],
        rows: seq_rows(5),
        notices: Vec::new(),
        tag: "DELETE 5".to_owned(),
        error_at_row: None,
        wait_cancel_at_row: None,
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("r2-nocursor", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // DELETE ... RETURNING is mutating: must NOT keep a cursor.
    let del = f.db.run_query(run_in(&sess.session_id, "DELETE FROM t RETURNING id", 2)).await.unwrap();
    assert!(!del.results[0].has_more && del.results[0].cut);
    assert_eq!(del.results[0].rows.len(), 2);
    assert_eq!(code(f.db.fetch_page(&sess.session_id, "", &del.query_id, 2).await), Code::DatabaseCursorExpired);

    // Non-last SELECT must NOT keep a cursor.
    let multi = f.db.run_query(run_in(&sess.session_id, "SELECT 1; DELETE FROM t", 2)).await.unwrap();
    assert!(!multi.results[0].has_more && multi.results[0].cut);
    f.db.close().await;
}

#[tokio::test]
async fn rule3_exact_has_more_and_held_rows_never_dropped() {
    for total in [3usize, 4, 5, 8] {
        let pg = FakePgExt::start(ExtConfig::new(move |_| ExtAction::Portal {
            cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
            rows: seq_rows(total),
            notices: Vec::new(),
            tag: format!("SELECT {total}"),
            error_at_row: None,
            wait_cancel_at_row: None,
        }))
        .await;
        let f = Fixture::new().await;
        let c = f.save(pg_draft(&format!("r3-{total}"), pg.addr.port(), "dev"), "").await.unwrap();
        let sess = f.db.open_session(&c.id, "", "").await.unwrap();

        let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 4)).await.unwrap();
        let mut collected: Vec<i64> = out.results[0].rows.iter().map(|r| r[0].int_value).collect();
        let expect_more = total > 4;
        assert_eq!(out.results[0].has_more, expect_more, "total={total}");

        if expect_more {
            let p2 = f.db.fetch_page(&sess.session_id, "", &out.query_id, 4).await.unwrap();
            collected.extend(p2.rows.iter().map(|r| r[0].int_value));
            assert!(!p2.has_more, "total={total}");
        }
        let want: Vec<i64> = (0..i64::try_from(total).unwrap()).collect();
        assert_eq!(collected, want, "no row may be dropped or duplicated for total={total}");
        f.db.close().await;
    }
}

#[tokio::test]
async fn rule4_idle_expiry_admitted_run_closes_before_warning_and_refused_run_keeps_cursor() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("SET") {
            ExtAction::SetParam { name: "standard_conforming_strings".to_owned(), value: "off".to_owned() }
        } else {
            ExtAction::Portal {
                cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
                rows: seq_rows(6),
                notices: Vec::new(),
                tag: "SELECT 6".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: None,
            }
        }
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r4-cursor", pg.addr.port(), "prod"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // Admitted run refused with warning_required closes the previous cursor.
    let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert!(out.results[0].has_more);
    // Refused as empty SQL keeps cursor.
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "   ", 2)).await), Code::InvalidArgument);
    let p2 = f.db.fetch_page(&sess.session_id, "", &out.query_id, 2).await.unwrap();
    assert!(p2.has_more);
    // Refused as warning_required closes cursor (Rule 4).
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "DELETE FROM x", 2)).await), Code::DatabaseWarningRequired);
    assert_eq!(code(f.db.fetch_page(&sess.session_id, "", &out.query_id, 2).await), Code::DatabaseCursorExpired);

    // 5 min idle closes cursor on injected clock, without closing the 30 min session.
    let out2 = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert!(out2.results[0].has_more);
    tokio::time::sleep(Duration::from_millis(20)).await;
    tokio::time::pause();
    f.clock.advance(CURSOR_IDLE_TIMEOUT + Duration::from_secs(1));
    tokio::time::advance(Duration::from_secs(15)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::resume();
    assert_eq!(code(f.db.fetch_page(&sess.session_id, "", &out2.query_id, 2).await), Code::DatabaseCursorExpired);
    assert!(SESSION_IDLE_TIMEOUT > CURSOR_IDLE_TIMEOUT);
    // Session itself is still alive.
    let alive = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert_eq!(alive.results[0].rows.len(), 2);
    f.db.close().await;
}

#[tokio::test]
async fn rule5_suspended_cancel_false_error_mid_fetch_and_no_history() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Portal {
        cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
        rows: seq_rows(6),
        notices: Vec::new(),
        tag: "SELECT 6".to_owned(),
        error_at_row: Some((3, "22012".to_owned(), "division by zero".to_owned())),
        wait_cancel_at_row: None,
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r5-fetch", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert!(out.results[0].has_more);
    // Suspended cursor is not running.
    assert!(!f.db.cancel_query(&sess.session_id, "").await.unwrap());

    // Error mid-FetchPage is returned in result error, closes cursor, writes no history.
    let p2 = f.db.fetch_page(&sess.session_id, "", &out.query_id, 2).await.unwrap();
    assert_eq!(p2.error.as_ref().unwrap().sql_state, "22012");
    assert!(!p2.has_more);
    assert_eq!(code(f.db.fetch_page(&sess.session_id, "", &out.query_id, 2).await), Code::DatabaseCursorExpired);
    assert_eq!(f.db.list_history(&c.id, "", "", 10).await.unwrap().len(), 1, "FetchPage writes no history entry");
    f.db.close().await;
}

#[tokio::test]
async fn rule6_caller_drop_autocommit_cancels_and_in_tx_keeps_cursor() {
    let started = Arc::new(Notify::new());
    let cancel_seen = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
        cancel_seen: Some(Arc::clone(&cancel_seen)),
        ..ExtConfig::new(|sql| {
            if sql.starts_with("BEGIN") || sql.starts_with("ROLLBACK") || sql.starts_with("COMMIT") {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: sql.to_owned() }
            } else {
                ExtAction::Portal {
                    cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
                    rows: seq_rows(6),
                    notices: Vec::new(),
                    tag: "SELECT 6".to_owned(),
                    error_at_row: None,
                    wait_cancel_at_row: Some(3),
                }
            }
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r6-drop", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // Autocommit: dropping FetchPage sends CancelRequest.
    let out = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    let wait_c = cancel_seen.notified();
    tokio::pin!(wait_c);
    wait_c.as_mut().enable();
    let (db_c, sid, qid) = (Arc::clone(&f.db), sess.session_id.clone(), out.query_id.clone());
    let fp = tokio::spawn(async move { db_c.fetch_page(&sid, "", &qid, 2).await });
    started.notified().await;
    fp.abort();
    let _ = fp.await;
    tokio::time::timeout(Duration::from_secs(5), wait_c).await.unwrap();
    assert_eq!(pg.cancels().len(), 1, "autocommit FetchPage drop must send CancelRequest");
    // Wait for actor to finish handling the canceled statement before starting BEGIN.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if !f.db.transaction_state(&sess.session_id, "").await.unwrap().running {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    // Inside user transaction: CancelQuery still cancels, cursor closes cleanly.
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 2)).await.unwrap();
    let out_tx = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    let wait_started = started.notified();
    tokio::pin!(wait_started);
    wait_started.as_mut().enable();
    let (db_c, sid, qid) = (Arc::clone(&f.db), sess.session_id.clone(), out_tx.query_id.clone());
    let fp2 = tokio::spawn(async move { db_c.fetch_page(&sid, "", &qid, 2).await });
    tokio::time::timeout(Duration::from_secs(5), wait_started).await.unwrap();
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    let canceled = fp2.await.unwrap().unwrap();
    assert_eq!(canceled.error.as_ref().unwrap().error_code, Code::Canceled);
    let tx = f.db.transaction_state(&sess.session_id, "").await.unwrap();
    assert!(tx.open && tx.failed);
    f.db.rollback(&sess.session_id, "").await.unwrap();
    f.db.close().await;
}

#[tokio::test]
async fn rule6_caller_drop_in_tx_sends_no_cancel_and_holds_rows() {
    let pause_seen = Arc::new(Notify::new());
    let pause_release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        batch_pause_at: Some((3, Arc::clone(&pause_seen), Arc::clone(&pause_release))),
        ..ExtConfig::new(|sql| {
            if sql.starts_with("BEGIN") || sql.starts_with("ROLLBACK") || sql.starts_with("COMMIT") {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: sql.to_owned() }
            } else {
                ExtAction::Portal {
                    cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
                    rows: seq_rows(6),
                    notices: Vec::new(),
                    tag: "SELECT 6".to_owned(),
                    error_at_row: None,
                    wait_cancel_at_row: None,
                }
            }
        })
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r6-in-tx-drop", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    f.db.run_query(run_in(&sess.session_id, "BEGIN", 10)).await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(5), f.db.run_query(run_in(&sess.session_id, "SELECT i", 2))).await.unwrap().unwrap();
    assert_eq!(out.results[0].rows.iter().map(|r| r[0].int_value).collect::<Vec<_>>(), vec![0, 1]);
    assert!(out.results[0].has_more);

    let wait_pause = pause_seen.notified();
    tokio::pin!(wait_pause);
    wait_pause.as_mut().enable();
    let (db_c, sid, qid) = (Arc::clone(&f.db), sess.session_id.clone(), out.query_id.clone());
    let fp = tokio::spawn(async move { db_c.fetch_page(&sid, "", &qid, 2).await });
    tokio::time::timeout(Duration::from_secs(5), wait_pause).await.unwrap();
    // Drop caller mid-batch inside transaction, then release server batch.
    fp.abort();
    let _ = fp.await;
    pause_release.notify_waiters();

    // Wait until the actor finishes the in-flight batch and goes idle.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let st = f.db.transaction_state(&sess.session_id, "").await.unwrap();
            if !st.running {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(pg.cancels().is_empty(), "in-tx FetchPage drop must never send CancelRequest");
    let tx = f.db.transaction_state(&sess.session_id, "").await.unwrap();
    assert!(tx.open && !tx.failed);

    // Next FetchPage receives ALL remaining rows intact (none dropped).
    let rest =
        tokio::time::timeout(Duration::from_secs(5), f.db.fetch_page(&sess.session_id, "", &out.query_id, 10)).await.unwrap().unwrap();
    assert_eq!(rest.rows.iter().map(|r| r[0].int_value).collect::<Vec<_>>(), vec![2, 3, 4, 5]);
    assert!(!rest.has_more);
    f.db.rollback(&sess.session_id, "").await.unwrap();
    f.db.close().await;
}
