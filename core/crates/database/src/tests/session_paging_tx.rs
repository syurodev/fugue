//! FUG-672 part 3b: paging inside a user transaction when the caller leaves, and the replies and
//! cancellation around `Commit` (second review of PR #780).

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use tokio::sync::{oneshot, Notify};
use tokio_util::sync::CancellationToken;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::fake_pg_ext_portal::ExtFaults;
use super::{draft, Fixture};
use crate::session::SessionCmd;
use crate::{Auth, Draft, QueryResult, RunInput, RunOutput, SaveMode, SslChoice, SslMode, CURSOR_IDLE_TIMEOUT};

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

fn portal(cols: Vec<ExtCol>, rows: Vec<Vec<Option<Vec<u8>>>>) -> ExtAction {
    let tag = format!("SELECT {}", rows.len());
    ExtAction::Portal { cols, rows, notices: Vec::new(), tag, error_at_row: None, wait_cancel_at_row: None }
}

fn handler(sql: &str, rows: &[Vec<Option<Vec<u8>>>]) -> ExtAction {
    if sql.starts_with("SELECT") {
        let cols = (0..rows[0].len()).map(|i| ExtCol { name: format!("c{i}"), oid: if i == 0 { 23 } else { 25 } }).collect();
        portal(cols, rows.to_vec())
    } else {
        ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: sql.to_owned() }
    }
}

fn seq_rows(n: usize) -> Vec<Vec<Option<Vec<u8>>>> {
    (1..=n).map(|i| vec![Some(i.to_string().into_bytes())]).collect()
}

fn ints(res: &QueryResult) -> Vec<i64> {
    res.rows.iter().map(|r| r[0].int_value).collect()
}

/// `BEGIN`, then a run that keeps a cursor after its first page of 2 rows.
async fn open_tx_cursor(name: &str, pg: &FakePgExt) -> (Fixture, String, RunOutput) {
    let f = Fixture::new().await;
    let c = f.save(pg_draft(name, pg.addr.port()), "").await.unwrap();
    let sid = f.db.open_session(&c.id, "", "").await.unwrap().session_id;
    f.db.run_query(run_in(&sid, "BEGIN", 10)).await.unwrap();
    let out = f.db.run_query(run_in(&sid, "SELECT i", 2)).await.unwrap();
    assert_eq!(ints(&out.results[0]), vec![1, 2]);
    assert!(out.results[0].has_more);
    (f, sid, out)
}

/// Enqueues a `FetchPage` whose caller has already left.
fn send_departed(f: &Fixture, sid: &str, query_id: &str, page_rows: usize) -> oneshot::Receiver<Result<QueryResult, Error>> {
    let caller_cancel = CancellationToken::new();
    caller_cancel.cancel();
    let (reply, rx) = oneshot::channel();
    let cmd = SessionCmd::FetchPage { query_id: query_id.to_owned(), page_rows, caller_cancel, reply };
    assert!(f.db.sessions.get_live(sid, f.clock_now()).unwrap().tx.send(cmd).is_ok());
    rx
}

#[tokio::test]
async fn departed_fetch_page_in_tx_keeps_cursor_and_every_row() {
    for page_rows in [2usize, 5] {
        let pg = FakePgExt::start(ExtConfig::new(|sql| handler(sql, &seq_rows(100)))).await;
        let (f, sid, out) = open_tx_cursor("tx-departed", &pg).await;
        let _ = send_departed(&f, &sid, &out.query_id, page_rows).await.unwrap();
        let next = f.db.fetch_page(&sid, "", &out.query_id, 2).await.unwrap();
        assert_eq!(ints(&next), vec![3, 4], "page_rows={page_rows}");
        assert!(next.has_more);
        assert!(pg.cancels().is_empty());
        let tx = f.db.transaction_state(&sid, "").await.unwrap();
        assert!(tx.open && !tx.failed);
        f.db.close().await;
    }
}

#[tokio::test]
async fn departed_fetch_page_in_tx_does_not_consume_held_rows() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| handler(sql, &seq_rows(100)))).await;
    let (f, sid, out) = open_tx_cursor("tx-held", &pg).await;
    let _ = send_departed(&f, &sid, &out.query_id, 1).await.unwrap();
    let next = f.db.fetch_page(&sid, "", &out.query_id, 1).await.unwrap();
    assert_eq!(ints(&next), vec![3]);
    f.db.close().await;
}

#[tokio::test]
async fn cancel_query_still_cancels_a_departed_fetch_page_in_tx() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| handler(sql, &seq_rows(100)))).await;
    let (f, sid, out) = open_tx_cursor("tx-departed-cancel", &pg).await;
    // Both commands are queued before the actor runs again.
    let page = send_departed(&f, &sid, &out.query_id, 5);
    let (reply, canceled) = oneshot::channel();
    assert!(f.db.sessions.get_live(&sid, f.clock_now()).unwrap().tx.send(SessionCmd::CancelQuery { reply }).is_ok());
    assert!(canceled.await.unwrap().unwrap());
    assert_eq!(page.await.unwrap().unwrap().error.unwrap().error_code, Code::Canceled);
    f.db.close().await;
}

#[tokio::test]
async fn pause_after_an_oversized_row_still_ends_the_result_cut() {
    let small = |i: usize| -> Vec<Option<Vec<u8>>> {
        let mut row = vec![Some(i.to_string().into_bytes())];
        row.extend((0..420).map(|_| Some(b"a".to_vec())));
        row
    };
    let mut rows: Vec<_> = (1..=7).map(small).collect();
    // Row 5 keeps 420 cell previews of 64 KiB, more than the 24 MiB response budget.
    let wide = vec![b'x'; 70_000];
    rows[4].iter_mut().skip(1).for_each(|c| *c = Some(wide.clone()));
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        batch_pause_at: Some((3, Arc::clone(&paused), Arc::clone(&release))),
        ..ExtConfig::new(move |sql| handler(sql, &rows))
    })
    .await;
    let (f, sid, out) = open_tx_cursor("tx-oversized", &pg).await;

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db_c, s, qid) = (Arc::clone(&f.db), sid.clone(), out.query_id.clone());
    let fp = tokio::spawn(async move { db_c.fetch_page(&s, "", &qid, 4).await });
    tokio::time::timeout(Duration::from_secs(5), wait_p).await.unwrap();
    fp.abort();
    let _ = fp.await;
    release.notify_waiters();
    tokio::time::timeout(Duration::from_secs(20), async {
        while f.db.transaction_state(&sid, "").await.unwrap().running {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let executes = pg.obs.lock().unwrap().execute_limits.len();
    let next = f.db.fetch_page(&sid, "", &out.query_id, 4).await.unwrap();
    assert_eq!(ints(&next), vec![3, 4]);
    assert!(next.cut && !next.has_more);
    assert_eq!(pg.obs.lock().unwrap().execute_limits.len(), executes, "no row past the dropped one may be fetched");
    f.db.close().await;
}

#[tokio::test]
async fn commit_and_rollback_replies_are_not_running() {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        // Execute 1 is BEGIN, execute 2 is COMMIT.
        faults: ExtFaults { pause_before_execute: Some((2, Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(|sql| handler(sql, &[]))
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("tx-running", pg.addr.port()), "").await.unwrap();
    let sid = f.db.open_session(&c.id, "", "").await.unwrap().session_id;
    f.db.run_query(run_in(&sid, "BEGIN", 10)).await.unwrap();

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db_c, s) = (Arc::clone(&f.db), sid.clone());
    let commit = tokio::spawn(async move { db_c.commit(&s, "").await });
    tokio::time::timeout(Duration::from_secs(5), wait_p).await.unwrap();
    assert!(f.db.transaction_state(&sid, "").await.unwrap().running);
    release.notify_waiters();
    let after = commit.await.unwrap().unwrap();
    assert!(!after.running && !after.open);
    assert!(!f.db.rollback(&sid, "").await.unwrap().running);
    f.db.close().await;
}

#[tokio::test]
async fn cancel_query_during_cursor_close_keeps_the_transaction() {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { pause_on_close: Some((Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(|sql| handler(sql, &seq_rows(10)))
    })
    .await;
    let (f, sid, _) = open_tx_cursor("tx-close-cancel", &pg).await;

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db_c, s) = (Arc::clone(&f.db), sid.clone());
    let commit = tokio::spawn(async move { db_c.commit(&s, "").await });
    tokio::time::timeout(Duration::from_secs(5), wait_p).await.unwrap();
    assert!(!f.db.cancel_query(&sid, "").await.unwrap(), "closing a cursor is not cancellable");
    release.notify_waiters();
    assert!(!commit.await.unwrap().unwrap().open);
    assert!(pg.cancels().is_empty());
    assert!(f.db.transaction_state(&sid, "").await.is_ok());
    f.db.close().await;
}

#[tokio::test]
async fn cancel_query_cancels_a_run_waiting_for_the_cursor_close() {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { pause_on_close: Some((Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(|sql| handler(sql, &seq_rows(10)))
    })
    .await;
    let (f, sid, _) = open_tx_cursor("tx-run-cancel", &pg).await;

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    let (db_c, s) = (Arc::clone(&f.db), sid.clone());
    let run = tokio::spawn(async move { db_c.run_query(run_in(&s, "SELECT waiting", 2)).await });
    tokio::time::timeout(Duration::from_secs(5), wait_p).await.unwrap();
    assert!(f.db.cancel_query(&sid, "").await.unwrap());
    assert!(f.db.cancel_query(&sid, "").await.unwrap(), "the run is still waiting");
    release.notify_waiters();

    let out = run.await.unwrap().unwrap();
    assert_eq!(out.results.len(), 1);
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    assert!(!pg.obs.lock().unwrap().parsed.iter().any(|q| q.contains("waiting")), "no statement of a canceled run is sent");
    assert_eq!(pg.obs.lock().unwrap().close_count, 1, "the old cursor is still closed");
    assert!(pg.cancels().is_empty());
    let tx = f.db.transaction_state(&sid, "").await.unwrap();
    assert!(tx.open && !tx.failed);
    let next = f.db.run_query(run_in(&sid, "SELECT again", 2)).await.unwrap();
    assert!(next.results[0].error.is_none());
    assert_eq!(ints(&next.results[0]), vec![1, 2]);
    f.db.close().await;
}

#[tokio::test]
async fn a_long_fetch_page_in_tx_restarts_the_cursor_idle_time() {
    for caller_leaves in [true, false] {
        let paused = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let pg = FakePgExt::start(ExtConfig {
            batch_pause_at: Some((3, Arc::clone(&paused), Arc::clone(&release))),
            ..ExtConfig::new(|sql| handler(sql, &seq_rows(100)))
        })
        .await;
        let (f, sid, out) = open_tx_cursor("tx-idle", &pg).await;

        let wait_p = paused.notified();
        tokio::pin!(wait_p);
        wait_p.as_mut().enable();
        let (db_c, s, qid) = (Arc::clone(&f.db), sid.clone(), out.query_id.clone());
        let fp = tokio::spawn(async move { db_c.fetch_page(&s, "", &qid, 2).await });
        tokio::time::timeout(Duration::from_secs(5), wait_p).await.unwrap();
        f.clock.advance(CURSOR_IDLE_TIMEOUT + Duration::from_secs(1));
        let want = if caller_leaves {
            fp.abort();
            let _ = fp.await;
            release.notify_waiters();
            vec![3, 4]
        } else {
            release.notify_waiters();
            assert_eq!(ints(&fp.await.unwrap().unwrap()), vec![3, 4]);
            vec![5, 6]
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while f.db.transaction_state(&sid, "").await.unwrap().running {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();

        let next = f.db.fetch_page(&sid, "", &out.query_id, 2).await.unwrap();
        assert_eq!(ints(&next), want, "caller_leaves={caller_leaves}");
        f.db.close().await;
    }
}
