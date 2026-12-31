//! FUG-672 part 3b: commands that arrive while an expired idle cursor is closing are held and then
//! answered, not rejected as busy.

use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::fake_pg_ext_portal::ExtFaults;
use super::{code, draft, Fixture};
use crate::{Auth, Draft, RunInput, SaveMode, SslChoice, SslMode, CURSOR_IDLE_TIMEOUT};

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
        page_rows: 2,
        acknowledged_warning: false,
    }
}

fn handler(sql: &str) -> ExtAction {
    if sql.starts_with("SELECT") {
        let rows = (1..=10).map(|i| vec![Some(i.to_string().into_bytes())]).collect();
        let cols = vec![ExtCol { name: "i".to_owned(), oid: 23 }];
        ExtAction::Portal { cols, rows, notices: Vec::new(), tag: "SELECT 10".to_owned(), error_at_row: None, wait_cancel_at_row: None }
    } else {
        ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: sql.to_owned() }
    }
}

struct Closing {
    f: Fixture,
    pg: FakePgExt,
    sid: String,
    query_id: String,
    release: Arc<Notify>,
}

/// A session inside `BEGIN` whose expired idle cursor is closing: the server holds the `Close`.
async fn closing_idle_cursor(name: &str) -> Closing {
    let paused = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        faults: ExtFaults { pause_on_close: Some((Arc::clone(&paused), Arc::clone(&release))), ..Default::default() },
        ..ExtConfig::new(handler)
    })
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft(name, pg.addr.port()), "").await.unwrap();
    let sid = f.db.open_session(&c.id, "", "").await.unwrap().session_id;
    f.db.run_query(run_in(&sid, "BEGIN")).await.unwrap();
    let query_id = f.db.run_query(run_in(&sid, "SELECT i")).await.unwrap().query_id;

    let wait_p = paused.notified();
    tokio::pin!(wait_p);
    wait_p.as_mut().enable();
    f.clock.advance(CURSOR_IDLE_TIMEOUT + Duration::from_secs(1));
    // Any command wakes the actor, which then finds the cursor expired.
    assert!(!f.db.cancel_query(&sid, "").await.unwrap());
    tokio::time::timeout(Duration::from_secs(5), wait_p).await.unwrap();
    Closing { f, pg, sid, query_id, release }
}

/// Waits until the closing actor has held the command of `task`; fails if it was answered instead.
async fn held<T: Debug>(f: &Fixture, task: &mut JoinHandle<T>) {
    tokio::time::timeout(Duration::from_secs(5), async {
        tokio::select! {
            biased;
            out = task => panic!("answered during the idle close: {out:?}"),
            () = f.db.sessions.cmd_held.notified() => {}
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn fetch_page_during_idle_close_finds_the_cursor_expired() {
    let t = closing_idle_cursor("idle-fetch").await;
    let (db, sid, qid) = (Arc::clone(&t.f.db), t.sid.clone(), t.query_id.clone());
    let mut page = tokio::spawn(async move { db.fetch_page(&sid, "", &qid, 2).await });
    held(&t.f, &mut page).await;
    t.release.notify_waiters();
    assert_eq!(code(page.await.unwrap()), Code::DatabaseCursorExpired);
    t.f.db.close().await;
}

#[tokio::test]
async fn run_query_during_idle_close_runs_after_it() {
    let t = closing_idle_cursor("idle-run").await;
    let (db, sid) = (Arc::clone(&t.f.db), t.sid.clone());
    let mut run = tokio::spawn(async move { db.run_query(run_in(&sid, "SELECT later")).await });
    held(&t.f, &mut run).await;
    t.release.notify_waiters();
    let out = run.await.unwrap().unwrap();
    assert!(out.results[0].error.is_none());
    assert_eq!(out.results[0].rows.len(), 2);
    t.f.db.close().await;
}

#[tokio::test]
async fn commit_and_rollback_during_idle_close_run_after_it() {
    for commit in [true, false] {
        let t = closing_idle_cursor("idle-tx").await;
        let (db, sid) = (Arc::clone(&t.f.db), t.sid.clone());
        let mut end = tokio::spawn(async move {
            if commit {
                db.commit(&sid, "").await
            } else {
                db.rollback(&sid, "").await
            }
        });
        held(&t.f, &mut end).await;
        t.release.notify_waiters();
        assert!(!end.await.unwrap().unwrap().open);
        t.f.db.close().await;
    }
}

#[tokio::test]
async fn held_commands_run_in_arrival_order() {
    let t = closing_idle_cursor("idle-order").await;
    let (db, sid, qid) = (Arc::clone(&t.f.db), t.sid.clone(), t.query_id.clone());
    let mut page = tokio::spawn(async move { db.fetch_page(&sid, "", &qid, 2).await });
    held(&t.f, &mut page).await;
    let (db, sid) = (Arc::clone(&t.f.db), t.sid.clone());
    let mut commit = tokio::spawn(async move { db.commit(&sid, "").await });
    held(&t.f, &mut commit).await;
    let (db, sid) = (Arc::clone(&t.f.db), t.sid.clone());
    let mut run = tokio::spawn(async move { db.run_query(run_in(&sid, "SELECT later")).await });
    held(&t.f, &mut run).await;
    t.release.notify_waiters();
    assert_eq!(code(page.await.unwrap()), Code::DatabaseCursorExpired);
    assert!(!commit.await.unwrap().unwrap().open);
    assert!(run.await.unwrap().unwrap().results[0].error.is_none());
    let parsed = t.pg.obs.lock().unwrap().parsed.clone();
    assert_eq!(parsed[parsed.len() - 2..], ["COMMIT", "SELECT later"]);
    t.f.db.close().await;
}

#[tokio::test]
async fn cancel_query_during_idle_close_cancels_only_a_held_run() {
    let t = closing_idle_cursor("idle-cancel").await;
    assert!(!t.f.db.cancel_query(&t.sid, "").await.unwrap(), "nothing is held");
    let (db, sid) = (Arc::clone(&t.f.db), t.sid.clone());
    let mut run = tokio::spawn(async move { db.run_query(run_in(&sid, "SELECT later")).await });
    held(&t.f, &mut run).await;
    assert!(t.f.db.cancel_query(&t.sid, "").await.unwrap());
    assert!(t.f.db.cancel_query(&t.sid, "").await.unwrap(), "the run is still waiting");
    t.release.notify_waiters();
    let out = run.await.unwrap().unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    assert!(!t.pg.obs.lock().unwrap().parsed.iter().any(|q| q.contains("later")), "no statement of a canceled run is sent");
    assert!(t.pg.cancels().is_empty());
    assert!(t.f.db.transaction_state(&t.sid, "").await.unwrap().open);
    t.f.db.close().await;
}

#[tokio::test]
async fn close_during_idle_close_ends_at_once_and_answers_held_commands() {
    let t = closing_idle_cursor("idle-shut").await;
    let (db, sid) = (Arc::clone(&t.f.db), t.sid.clone());
    let mut run = tokio::spawn(async move { db.run_query(run_in(&sid, "SELECT later")).await });
    held(&t.f, &mut run).await;
    // The Close is never released; only closing the session ends the wait.
    tokio::time::timeout(Duration::from_secs(2), t.f.db.close_session(&t.sid, "")).await.unwrap().unwrap();
    assert_eq!(code(run.await.unwrap()), Code::DatabaseSessionNotFound);
    t.f.db.close().await;
}
