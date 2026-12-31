//! Targeted regression tests for PR #779 review findings 1, 2, 4, 5, and 6.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{code, draft, Fixture, CANARY};
use crate::{Auth, Draft, RunInput, SaveMode, SslChoice, SslMode};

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
        page_rows: 500,
        acknowledged_warning: false,
    }
}

#[tokio::test]
async fn finding1_copy_early_error_keeps_next_two_statements_in_step() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("COPY") {
            ExtAction::CopyInEarlyError
        } else if sql.contains("second") {
            ExtAction::Rows {
                cols: vec![ExtCol { name: "c".to_owned(), oid: 25 }],
                rows: vec![vec![Some(b"second".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        } else {
            ExtAction::Rows {
                cols: vec![ExtCol { name: "c".to_owned(), oid: 25 }],
                rows: vec![vec![Some(b"third".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("f1-copy-early", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let copy_res = f.db.run_query(run_in(&sess.session_id, "COPY v FROM STDIN")).await.unwrap();
    assert_eq!(copy_res.results[0].error.as_ref().unwrap().error_code, Code::DatabaseQueryFailed);

    let second = f.db.run_query(run_in(&sess.session_id, "SELECT 'second'")).await.unwrap();
    assert!(second.results[0].error.is_none());
    assert_eq!(second.results[0].rows[0][0].text, "second");

    let third = f.db.run_query(run_in(&sess.session_id, "SELECT 'third'")).await.unwrap();
    assert!(third.results[0].error.is_none());
    assert_eq!(third.results[0].rows[0][0].text, "third");
    f.db.close().await;
}

#[tokio::test]
async fn finding2_cancel_during_succeeding_stmt1_marks_stmt2_canceled() {
    let started = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
        ..ExtConfig::new(|sql| {
            if sql.starts_with("SELECT 1") {
                ExtAction::WaitCancelThenOk
            } else {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() }
            }
        })
    })
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("f2-cancel-ok", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "SELECT 1; SELECT 2")).await });
    started.notified().await;
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    let out = q.await.unwrap().unwrap();
    assert_eq!(out.results.len(), 2, "response must include canceled marker for stmt 2");
    assert!(out.results[0].error.is_none(), "stmt 1 succeeded");
    assert_eq!(out.results[0].rows[0][0].text, "ok");
    assert_eq!(out.results[1].error.as_ref().unwrap().error_code, Code::Canceled);
    assert_eq!(pg.queries().len(), 1, "stmt 2 must never run");
    f.db.close().await;
}

#[tokio::test]
async fn finding4_dropping_database_without_close_terminates_session_actor() {
    let terminated = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        terminate_seen: Some(Arc::clone(&terminated)),
        ..ExtConfig::new(|_| ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 1".to_owned() })
    })
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("f4-drop", pg.addr.port()), "").await.unwrap();
    let _sess = f.db.open_session(&c.id, "", "").await.unwrap();
    let weak_db = Arc::downgrade(&f.db);
    let wait_term = terminated.notified();
    tokio::pin!(wait_term);
    wait_term.as_mut().enable();
    drop(f);
    assert!(weak_db.upgrade().is_none(), "SessionActor must not keep Database alive");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if pg.obs.lock().unwrap().terminated_conns.contains(&2) {
                break;
            }
            wait_term.as_mut().await;
            wait_term.set(terminated.notified());
            wait_term.as_mut().enable();
            if pg.obs.lock().unwrap().terminated_conns.contains(&2) {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert!(pg.obs.lock().unwrap().terminated_conns.contains(&2), "session connection (2) must receive Terminate");
}

#[tokio::test]
async fn finding5_fatal_error_before_drop_preserves_sqlstate_and_scrubbed_message() {
    let msg = format!("terminating connection {}", CANARY);
    let pg = FakePgExt::start(ExtConfig {
        md5_auth: Some(("app".to_owned(), CANARY.to_owned())),
        ..ExtConfig::new(move |_| ExtAction::FatalErrorDrop { sqlstate: "57P01".to_owned(), message: msg.clone() })
    })
    .await;

    let f = Fixture::new().await;
    let mut d = pg_draft("f5-fatal", pg.addr.port());
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(SaveMode::UntilRestart);
    let c = f.save(d, CANARY).await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT 1")).await.unwrap();
    let err = out.results[0].error.as_ref().unwrap();
    assert_eq!(err.error_code, Code::DatabaseQueryFailed);
    assert_eq!(err.sql_state, "57P01");
    assert!(err.message.contains("terminating connection"));
    assert!(!err.message.contains(CANARY));
    assert_eq!(pg.queries().len(), 1, "must never retry");
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(code(f.db.run_query(run_in(&sess.session_id, "SELECT 1")).await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}

#[tokio::test]
async fn finding6_wide_statements_over_24mb_drop_columns_and_notices_with_cut() {
    let col_name = "c".repeat(4000);
    let notice_msg = "n".repeat(900);
    let pg = FakePgExt::start(ExtConfig::new(move |_| ExtAction::Rows {
        cols: (0..200).map(|i| ExtCol { name: format!("{i}_{col_name}"), oid: 25 }).collect(),
        rows: Vec::new(),
        notices: (0..20).map(|_| ("NOTICE".to_owned(), notice_msg.clone())).collect(),
        tag: "SELECT 0".to_owned(),
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("f6-wide", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    // 40 wide statements × (~800 KiB cols + ~18 KiB notices) ≈ 32.7 MiB > 24 MiB.
    let sql = std::iter::repeat_n("SELECT 0", 40).collect::<Vec<_>>().join(";");
    let out = f.db.run_query(run_in(&sess.session_id, &sql)).await.unwrap();
    assert_eq!(out.results.len(), 40, "every statement keeps its outcome");
    assert!(out.results.iter().all(|r| r.error.is_none()));
    let last = out.results.last().unwrap();
    assert!(last.cut, "late statements must be marked cut");
    assert!(last.columns.is_empty(), "columns must be dropped once over budget");
    assert!(last.notices.is_empty(), "notices must be dropped once over budget");
    let total: usize = out
        .results
        .iter()
        .map(|r| {
            r.columns.iter().map(|c| c.name.len() + c.type_name.len() + 16).sum::<usize>()
                + r.notices.iter().map(|n| n.len() + 8).sum::<usize>()
        })
        .sum();
    assert!(total < 24 * 1024 * 1024, "total={total}");
    f.db.close().await;
}
