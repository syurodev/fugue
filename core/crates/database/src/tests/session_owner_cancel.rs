//! FUG-313 tests ensuring disconnect does not cancel non-cancellable work (`COMMIT`,
//! in-transaction `FetchPage`), and closed owners cannot bind new sessions, reclaim, or add grants.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::fake_pg_ext_portal::ExtFaults;
use super::{code, draft, Fixture};
use crate::session::owner::{ClosedOwners, MAX_CLOSED_OWNERS};
use crate::{Auth, Draft, ExportGrantInput, RunInput, SaveMode, SslChoice, SslMode, SESSION_ORPHAN_GRACE};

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

fn handler(sql: &str, rows: &[Vec<Option<Vec<u8>>>]) -> ExtAction {
    if sql.eq_ignore_ascii_case("BEGIN") {
        ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
    } else if sql.eq_ignore_ascii_case("COMMIT") {
        ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "COMMIT".to_owned() }
    } else {
        ExtAction::Portal {
            cols: vec![ExtCol { name: "i".to_owned(), oid: 23 }],
            rows: rows.to_vec(),
            notices: Vec::new(),
            tag: format!("SELECT {}", rows.len()),
            error_at_row: None,
            wait_cancel_at_row: None,
        }
    }
}

fn seq_rows(n: usize) -> Vec<Vec<Option<Vec<u8>>>> {
    (1..=n).map(|i| vec![Some(i.to_string().into_bytes())]).collect()
}

fn ints(res: &crate::QueryResult) -> Vec<i64> {
    res.rows.iter().map(|r| r[0].int_value).collect()
}

#[tokio::test]
async fn disconnect_during_slow_commit_finishes_commit_without_cancel() {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        // Execute 1 is BEGIN, execute 2 is COMMIT.
        faults: ExtFaults { pause_before_execute: Some((2, Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(|sql| handler(sql, &[]))
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-slow-commit", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "owner-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 10)).await.unwrap();
    assert!(f.db.transaction_state(&sess.session_id, "").await.unwrap().open);

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let commit = tokio::spawn(async move { db.commit(&sid, "").await });
    tokio::time::timeout(WAIT, wait_p).await.unwrap();

    f.db.connection_closed("owner-1");
    release.notify_waiters();

    let after = tokio::time::timeout(WAIT, commit).await.unwrap().unwrap().unwrap();
    assert!(!after.open && !after.failed && !after.running, "COMMIT must finish cleanly on disconnect");
    assert!(pg.cancels().is_empty(), "disconnect during COMMIT must not send CancelRequest");
    f.db.close().await;
}

#[tokio::test]
async fn disconnect_during_in_tx_fetch_page_keeps_tx_and_cursor() {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let rows = seq_rows(6);
    let pg = FakePgExt::start(ExtConfig {
        batch_pause_at: Some((3, Arc::clone(&paused), Arc::clone(&release))),
        ..ExtConfig::new(move |sql| handler(sql, &rows))
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-intx-fetch", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "owner-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 2)).await.unwrap();
    let first = f.db.run_query(run_in(&sess.session_id, "SELECT i", 2)).await.unwrap();
    assert_eq!(ints(&first.results[0]), vec![1, 2]);

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db, sid, qid) = (Arc::clone(&f.db), sess.session_id.clone(), first.query_id.clone());
    let page2 = tokio::spawn(async move { db.fetch_page(&sid, "", &qid, 2).await });
    tokio::time::timeout(WAIT, wait_p).await.unwrap();

    f.db.connection_closed("owner-1");
    release.notify_waiters();

    let got = tokio::time::timeout(WAIT, page2).await.unwrap().unwrap().unwrap();
    assert!(got.error.is_none(), "in-tx FetchPage must finish without cancel error");
    assert_eq!(ints(&got), vec![3, 4]);
    assert!(got.has_more);
    assert!(pg.cancels().is_empty(), "disconnect during in-tx FetchPage must not send CancelRequest");

    f.clock.advance(HALF_GRACE);
    f.db.reclaim_session(&sess.session_id, "", "owner-2").await;
    let tx = f.db.transaction_state(&sess.session_id, "").await.unwrap();
    assert!(tx.open && !tx.failed, "transaction must stay open and not failed");

    let page3 = f.db.fetch_page(&sess.session_id, "", &first.query_id, 2).await.unwrap();
    assert_eq!(ints(&page3), vec![5, 6]);
    assert!(!page3.has_more);
    f.db.close().await;
}

#[tokio::test]
async fn closed_owner_cannot_open_reclaim_or_add_export_grant() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| handler(sql, &[]))).await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-closed-set", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "live-1").await.unwrap();

    f.db.connection_closed("dead-1");

    // 1. Late open_session_owned for a closed owner is refused immediately.
    let err = code(f.db.open_session_owned(&conn.id, "", "", "dead-1").await);
    assert_eq!(err, Code::Unavailable);

    // 2. Late reclaim_session for a closed owner leaves an orphaned session orphaned and expiring.
    f.db.connection_closed("live-1");
    f.db.reclaim_session(&sess.session_id, "", "dead-1").await;
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    assert_eq!(code(f.db.transaction_state(&sess.session_id, "").await), Code::DatabaseSessionNotFound);

    // 3. Late register_export_grant for a closed owner is refused without storing a grant.
    let sess2 = f.db.open_session_owned(&conn.id, "", "", "live-2").await.unwrap();
    let export_path = f.dir.join("dead-grant.csv");
    let g_err = code(
        f.db.register_export_grant(ExportGrantInput {
            session_id: sess2.session_id,
            workspace_id: String::new(),
            owner: "dead-1".to_owned(),
            path: export_path.to_string_lossy().into_owned(),
            overwrite_allowed: true,
        })
        .await,
    );
    assert_eq!(g_err, Code::Unavailable);
    assert_eq!(f.db.grants.live_count(), 0);
    f.db.close().await;
}

#[test]
fn closed_owners_set_is_bounded_fifo() {
    let mut closed = ClosedOwners::default();
    for i in 0..=MAX_CLOSED_OWNERS {
        closed.insert(&format!("conn-{i}"));
    }
    assert!(!closed.contains("conn-0"), "oldest closed owner must be evicted at bound");
    assert!(closed.contains(&format!("conn-{MAX_CLOSED_OWNERS}")));
}
