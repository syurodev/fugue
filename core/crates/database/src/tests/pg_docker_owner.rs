//! Real PostgreSQL 17 integration test for FUG-313: row lock released after orphan grace expiry,
//! and uncommitted change preserved when reclaimed inside the grace period.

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

fn run_in(session_id: &str, sql: &str) -> RunInput {
    RunInput {
        session_id: session_id.to_owned(),
        workspace_id: String::new(),
        sql: sql.to_owned(),
        page_rows: 0,
        acknowledged_warning: false,
    }
}

#[tokio::test]
#[ignore = "requires Docker: docker run --rm -d --name fugue-pg17 -e POSTGRES_PASSWORD=testpw -p 15432:5432 postgres:17 && FUGUE_TEST_PG_PORT=15432 cargo test --locked -p fugue-database pg_docker_owner -- --ignored"]
async fn disconnected_session_releases_row_lock_and_reclaim_keeps_tx() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15432);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let saved = f.save(pg_draft("real-pg17-owner", port), &pw).await.unwrap();

    // Setup table with a single row.
    let setup = f.db.open_session_owned(&saved.id, "", "", "setup").await.unwrap();
    f.db.run_query(run_in(&setup.session_id, "DROP TABLE IF EXISTS fugue_owner_it; CREATE TABLE fugue_owner_it (id int PRIMARY KEY, v int); INSERT INTO fugue_owner_it VALUES (1, 1)"))
        .await
        .unwrap();

    // Part A: drop owner holding a row lock; after grace expiry another connection updates the row.
    let owner1 = f.db.open_session_owned(&saved.id, "", "", "owner-1").await.unwrap();
    f.db.run_query(run_in(&owner1.session_id, "BEGIN; UPDATE fugue_owner_it SET v = 2 WHERE id = 1")).await.unwrap();
    f.db.connection_closed("owner-1");
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));

    tokio::time::timeout(WAIT, async {
        loop {
            if f.db.transaction_state(&owner1.session_id, "").await.is_err() && f.db.sessions.live_count() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(code(f.db.transaction_state(&owner1.session_id, "").await), Code::DatabaseSessionNotFound);

    let updated =
        f.db.run_query(run_in(&setup.session_id, "SET lock_timeout = '500ms'; UPDATE fugue_owner_it SET v = 3 WHERE id = 1"))
            .await
            .unwrap();
    assert!(updated.results.iter().all(|r| r.error.is_none()), "other connection must update row once lock is released");
    let check_a = f.db.run_query(run_in(&setup.session_id, "SELECT v FROM fugue_owner_it WHERE id = 1")).await.unwrap();
    assert_eq!(check_a.results[0].rows[0][0].int_value, 3);

    // Part B: reclaim inside grace keeps the uncommitted change past the original grace deadline.
    let owner3 = f.db.open_session_owned(&saved.id, "", "", "owner-3").await.unwrap();
    f.db.run_query(run_in(&owner3.session_id, "BEGIN; UPDATE fugue_owner_it SET v = 4 WHERE id = 1")).await.unwrap();
    f.db.connection_closed("owner-3");
    f.clock.advance(HALF_GRACE);

    f.db.reclaim_session(&owner3.session_id, "", "owner-4").await;
    assert!(f.db.transaction_state(&owner3.session_id, "").await.unwrap().open);

    f.clock.advance(SESSION_ORPHAN_GRACE * 2);
    let check_b = f.db.run_query(run_in(&owner3.session_id, "SELECT v FROM fugue_owner_it WHERE id = 1")).await.unwrap();
    assert!(check_b.results[0].error.is_none());
    assert_eq!(check_b.results[0].rows[0][0].int_value, 4, "uncommitted change must stay visible after reclaim");

    f.db.rollback(&owner3.session_id, "").await.unwrap();
    f.db.close_session(&owner3.session_id, "").await.unwrap();
    f.db.run_query(run_in(&setup.session_id, "DROP TABLE IF EXISTS fugue_owner_it")).await.unwrap();
    f.db.close_session(&setup.session_id, "").await.unwrap();
    f.db.close().await;
}
