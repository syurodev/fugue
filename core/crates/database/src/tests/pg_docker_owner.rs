//! Real PostgreSQL 17 integration test for FUG-313: row lock released after orphan grace expiry,
//! uncommitted change preserved on reclaim inside grace, and disconnect does not cancel a slow
//! `COMMIT` or an in-transaction `FetchPage`.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{code, draft, Fixture};
use crate::{Auth, RunInput, SslChoice, SslMode, SESSION_ORPHAN_GRACE};

const WAIT: Duration = Duration::from_secs(5);
const HALF_GRACE: Duration = Duration::from_secs(15);

fn pg_draft(name: &str, port: u16) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "postgres".to_owned();
    d.settings.database = "postgres".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.auth = Some(Auth::UserPassword);
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d
}

fn run_in(session_id: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: session_id.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

async fn wait_active(f: &Fixture, observer_sid: &str, needle: &str) {
    let poll_sql =
        format!("SELECT count(*) FROM pg_stat_activity WHERE query LIKE '%{needle}%' AND state = 'active' AND pid <> pg_backend_pid()");
    tokio::time::timeout(WAIT, async {
        loop {
            let active = f.db.run_query(run_in(observer_sid, &poll_sql, 0)).await.unwrap();
            if active.results[0].rows[0][0].int_value >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires Docker: docker run --rm -d --name fugue-pg17 -e POSTGRES_PASSWORD=testpw -p 15432:5432 postgres:17 && FUGUE_TEST_PG_PORT=15432 cargo test --locked -p fugue-database pg_docker_owner -- --ignored"]
async fn disconnected_session_releases_row_lock_and_reclaim_keeps_tx() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15432);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let saved = f.save(pg_draft("real-pg17-owner", port), &pw).await.unwrap();

    let setup = f.db.open_session_owned(&saved.id, "", "", "setup").await.unwrap();
    f.db.run_query(run_in(
        &setup.session_id,
        "DROP TABLE IF EXISTS fugue_owner_it; CREATE TABLE fugue_owner_it (id int PRIMARY KEY, v int); \
         INSERT INTO fugue_owner_it VALUES (1, 1)",
        0,
    ))
    .await
    .unwrap();

    // Part A: drop owner holding a row lock; after grace expiry another connection updates the row.
    let owner1 = f.db.open_session_owned(&saved.id, "", "", "owner-1").await.unwrap();
    f.db.run_query(run_in(&owner1.session_id, "BEGIN; UPDATE fugue_owner_it SET v = 2 WHERE id = 1", 0)).await.unwrap();
    f.db.connection_closed("owner-1");
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));

    tokio::time::timeout(WAIT, async {
        while f.db.transaction_state(&owner1.session_id, "").await.is_ok() || f.db.sessions.live_count() != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(code(f.db.transaction_state(&owner1.session_id, "").await), Code::DatabaseSessionNotFound);

    let updated =
        f.db.run_query(run_in(&setup.session_id, "SET lock_timeout = '500ms'; UPDATE fugue_owner_it SET v = 3 WHERE id = 1", 0))
            .await
            .unwrap();
    assert!(updated.results.iter().all(|r| r.error.is_none()), "other connection must update row once lock is released");
    assert_eq!(
        f.db.run_query(run_in(&setup.session_id, "SELECT v FROM fugue_owner_it WHERE id = 1", 0)).await.unwrap().results[0].rows[0][0]
            .int_value,
        3
    );

    // Part B: reclaim inside grace keeps the uncommitted change past the original grace deadline.
    let owner3 = f.db.open_session_owned(&saved.id, "", "", "owner-3").await.unwrap();
    f.db.run_query(run_in(&owner3.session_id, "BEGIN; UPDATE fugue_owner_it SET v = 4 WHERE id = 1", 0)).await.unwrap();
    f.db.connection_closed("owner-3");
    f.clock.advance(HALF_GRACE);
    f.db.reclaim_session(&owner3.session_id, "", "owner-4").await;
    assert!(f.db.transaction_state(&owner3.session_id, "").await.unwrap().open);
    f.clock.advance(SESSION_ORPHAN_GRACE * 2);
    let check_b = f.db.run_query(run_in(&owner3.session_id, "SELECT v FROM fugue_owner_it WHERE id = 1", 0)).await.unwrap();
    assert_eq!(check_b.results[0].rows[0][0].int_value, 4, "uncommitted change must stay visible after reclaim");
    f.db.rollback(&owner3.session_id, "").await.unwrap();
    f.db.close_session(&owner3.session_id, "").await.unwrap();

    // Part C: disconnect during a COMMIT slowed by a deferred trigger still commits the row.
    f.db.run_query(run_in(
        &setup.session_id,
        "DROP TABLE IF EXISTS fugue_owner_slow_commit; \
         CREATE TABLE fugue_owner_slow_commit (id int PRIMARY KEY); \
         CREATE OR REPLACE FUNCTION fugue_slow_commit_fn() RETURNS trigger LANGUAGE plpgsql AS \
         $$ BEGIN PERFORM pg_sleep(0.5); RETURN NEW; END $$; \
         CREATE CONSTRAINT TRIGGER fugue_slow_commit_tg AFTER INSERT ON fugue_owner_slow_commit \
         DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION fugue_slow_commit_fn()",
        0,
    ))
    .await
    .unwrap();
    let owner_c = f.db.open_session_owned(&saved.id, "", "", "owner-commit").await.unwrap();
    f.db.run_query(run_in(&owner_c.session_id, "BEGIN; INSERT INTO fugue_owner_slow_commit VALUES (42)", 0)).await.unwrap();
    let (db_c, sid_c) = (Arc::clone(&f.db), owner_c.session_id.clone());
    let committing = tokio::spawn(async move { db_c.commit(&sid_c, "").await });
    wait_active(&f, &setup.session_id, "COMMIT").await;
    f.db.connection_closed("owner-commit");
    let tx_after_c = tokio::time::timeout(WAIT, committing).await.unwrap().unwrap().unwrap();
    assert!(!tx_after_c.open && !tx_after_c.failed);
    let cnt = f.db.run_query(run_in(&setup.session_id, "SELECT count(*) FROM fugue_owner_slow_commit WHERE id = 42", 0)).await.unwrap();
    assert_eq!(cnt.results[0].rows[0][0].int_value, 1, "slow COMMIT must commit its row despite disconnect");
    f.db.close_session(&owner_c.session_id, "").await.unwrap();

    // Part C2: a typed COMMIT via RunQuery slowed by the deferred trigger commits row 43.
    let owner_c2 = f.db.open_session_owned(&saved.id, "", "", "owner-typed-commit").await.unwrap();
    f.db.run_query(run_in(&owner_c2.session_id, "BEGIN; INSERT INTO fugue_owner_slow_commit VALUES (43)", 0)).await.unwrap();
    let (db_c2, sid_c2) = (Arc::clone(&f.db), owner_c2.session_id.clone());
    let committing2 = tokio::spawn(async move { db_c2.run_query(run_in(&sid_c2, "COMMIT; SELECT 999", 0)).await });
    wait_active(&f, &setup.session_id, "COMMIT").await;
    f.db.connection_closed("owner-typed-commit");
    let out_c2 = tokio::time::timeout(WAIT, committing2).await.unwrap().unwrap().unwrap();
    assert!(out_c2.results[0].error.is_none(), "typed COMMIT must succeed despite disconnect");
    assert_eq!(out_c2.results[1].error.as_ref().unwrap().error_code, Code::Canceled);
    let cnt2 = f.db.run_query(run_in(&setup.session_id, "SELECT count(*) FROM fugue_owner_slow_commit WHERE id = 43", 0)).await.unwrap();
    assert_eq!(cnt2.results[0].rows[0][0].int_value, 1, "typed COMMIT must commit its row");
    f.db.close_session(&owner_c2.session_id, "").await.unwrap();

    // Part D: disconnect during an in-transaction FetchPage keeps transaction open and cursor live.
    let owner_f = f.db.open_session_owned(&saved.id, "", "", "owner-fetch").await.unwrap();
    f.db.run_query(run_in(&owner_f.session_id, "BEGIN", 16)).await.unwrap();
    let first = f.db.run_query(run_in(&owner_f.session_id, "SELECT pg_sleep(0.01), g FROM generate_series(1, 100) g", 16)).await.unwrap();
    assert!(first.results[0].has_more);
    let (db_f, sid_f, qid_f) = (Arc::clone(&f.db), owner_f.session_id.clone(), first.query_id.clone());
    let fetching = tokio::spawn(async move { db_f.fetch_page(&sid_f, "", &qid_f, 16).await });
    tokio::time::timeout(WAIT, async {
        while !f.db.transaction_state(&owner_f.session_id, "").await.unwrap().running {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    f.db.connection_closed("owner-fetch");
    let page2 = tokio::time::timeout(WAIT, fetching).await.unwrap().unwrap().unwrap();
    assert!(page2.error.is_none(), "in-tx FetchPage must succeed despite disconnect");
    assert!(!page2.rows.is_empty());

    f.db.reclaim_session(&owner_f.session_id, "", "owner-fetch-2").await;
    let tx_f = f.db.transaction_state(&owner_f.session_id, "").await.unwrap();
    assert!(tx_f.open && !tx_f.failed, "transaction must stay open and not failed");
    let page3 = f.db.fetch_page(&owner_f.session_id, "", &first.query_id, 16).await.unwrap();
    assert!(page3.error.is_none() && !page3.rows.is_empty(), "next FetchPage must return more rows");
    f.db.rollback(&owner_f.session_id, "").await.unwrap();
    f.db.close_session(&owner_f.session_id, "").await.unwrap();

    // Part E: in-tx FetchPage blocked on an advisory lock releases its row lock after grace with no call.
    f.db.run_query(run_in(&setup.session_id, "SELECT pg_advisory_lock(77313)", 0)).await.unwrap();
    let owner_e = f.db.open_session_owned(&saved.id, "", "", "owner-lock").await.unwrap();
    f.db.run_query(run_in(&owner_e.session_id, "BEGIN; UPDATE fugue_owner_it SET v = 9 WHERE id = 1", 16)).await.unwrap();
    let first_e = tokio::time::timeout(
        WAIT,
        f.db.run_query(run_in(
            &owner_e.session_id,
            "SELECT CASE WHEN g > 24 THEN pg_advisory_lock(77313) END, g FROM generate_series(1, 40) g",
            16,
        )),
    )
    .await
    .unwrap()
    .unwrap();
    let (db_e, sid_e, qid_e) = (Arc::clone(&f.db), owner_e.session_id.clone(), first_e.query_id.clone());
    let blocked = tokio::spawn(async move { db_e.fetch_page(&sid_e, "", &qid_e, 16).await });
    wait_active(&f, &setup.session_id, "pg_advisory_lock").await;
    f.db.connection_closed("owner-lock");
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    tokio::time::timeout(WAIT, async {
        while f.db.sessions.live_count() != 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let blocked_res = tokio::time::timeout(WAIT, blocked).await.unwrap().unwrap();
    assert!(blocked_res.is_err() || blocked_res.as_ref().is_ok_and(|r| r.error.is_some()));
    let upd_e =
        f.db.run_query(run_in(&setup.session_id, "SET lock_timeout = '500ms'; UPDATE fugue_owner_it SET v = 10 WHERE id = 1", 0))
            .await
            .unwrap();
    assert!(upd_e.results.iter().all(|r| r.error.is_none()), "row lock must be released after grace with no call");
    f.db.run_query(run_in(&setup.session_id, "SELECT pg_advisory_unlock(77313)", 0)).await.unwrap();

    f.db.run_query(run_in(
        &setup.session_id,
        "DROP TABLE IF EXISTS fugue_owner_slow_commit; DROP FUNCTION IF EXISTS fugue_slow_commit_fn(); \
         DROP TABLE IF EXISTS fugue_owner_it",
        0,
    ))
    .await
    .unwrap();
    f.db.close_session(&setup.session_id, "").await.unwrap();
    f.db.close().await;
}
