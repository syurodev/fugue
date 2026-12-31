//! Real PostgreSQL 17 integration tests (ignored unless explicitly run with Docker).

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio_util::sync::CancellationToken;

use super::{draft, secret, Fixture};
use crate::{Auth, DbValueKind, RunInput, Secrets, SslChoice, SslMode, TestInput};

fn pg_draft(name: &str, port: u16, ssl_mode: SslMode, ca_path: String) -> crate::Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "postgres".to_owned();
    d.settings.database = "postgres".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.auth = Some(Auth::UserPassword);
    d.ssl_mode = SslChoice::Mode(ssl_mode);
    d.settings.ssl_ca_path = ca_path;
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

async fn run_session_suite(f: &Fixture, conn_id: &str) {
    let s1 = f.db.open_session(conn_id, "", "").await.unwrap();
    let s2 = f.db.open_session(conn_id, "", "").await.unwrap();

    // 1. All value types.
    let vals =
        f.db.run_query(run_in(
            &s1.session_id,
            "SELECT NULL::text, true, 42::int4, 9007199254740993::int8, 12.34::numeric, 3.5::float8, \
             '\\xdeadbeef'::bytea, DATE '2026-12-31', TIME '12:34:56', TIMETZ '12:34:56+07', \
             TIMESTAMPTZ '2026-12-31 12:34:56+07', '{\"a\":1}'::jsonb, 'hello'::text, ARRAY[1,2]::int4[]",
        ))
        .await
        .unwrap();
    let row = &vals.results[0].rows[0];
    assert_eq!(row[0].kind, DbValueKind::Null);
    assert_eq!((row[1].kind, row[1].bool_value), (DbValueKind::Bool, true));
    assert_eq!((row[2].kind, row[2].int_value), (DbValueKind::Int, 42));
    assert_eq!((row[3].kind, row[3].text.as_str()), (DbValueKind::BigInt, "9007199254740993"));
    assert_eq!(row[4].kind, DbValueKind::Decimal);
    assert_eq!(row[5].kind, DbValueKind::Float);
    assert_eq!((row[6].kind, row[6].text.as_str()), (DbValueKind::Binary, "deadbeef"));
    assert_eq!(row[7].kind, DbValueKind::Date);
    assert_eq!(row[8].kind, DbValueKind::Time);
    assert_eq!((row[9].kind, vals.results[0].columns[9].type_name.as_str()), (DbValueKind::Time, "timetz"));
    assert_eq!(row[10].kind, DbValueKind::Timestamp);
    assert_eq!(row[11].kind, DbValueKind::Json);
    assert_eq!((row[12].kind, row[12].text.as_str()), (DbValueKind::Text, "hello"));
    assert_eq!((row[13].kind, vals.results[0].columns[13].type_name.as_str()), (DbValueKind::Other, "_int4"));

    // 2. Multiple statements & transaction isolation across sessions.
    let multi =
        f.db.run_query(run_in(&s1.session_id, "DROP TABLE IF EXISTS fugue_sess_it; CREATE TABLE fugue_sess_it (v int)")).await.unwrap();
    assert_eq!(multi.results.len(), 2);
    f.db.run_query(run_in(&s1.session_id, "BEGIN; INSERT INTO fugue_sess_it VALUES (7)")).await.unwrap();
    let unseen = f.db.run_query(run_in(&s2.session_id, "SELECT count(*) FROM fugue_sess_it")).await.unwrap();
    assert_eq!(unseen.results[0].rows[0][0].int_value, 0, "uncommitted row must not be visible in another session");
    f.db.run_query(run_in(&s1.session_id, "COMMIT")).await.unwrap();
    let seen = f.db.run_query(run_in(&s2.session_id, "SELECT count(*) FROM fugue_sess_it")).await.unwrap();
    assert_eq!(seen.results[0].rows[0][0].int_value, 1);

    // 3. COPY FROM STDIN (table, view, raising BEFORE STATEMENT trigger) and COPY TO STDOUT refused,
    // and the next two statements each receive their own row without desync.
    f.db.run_query(run_in(
        &s1.session_id,
        "DROP VIEW IF EXISTS fugue_sess_view; \
         CREATE VIEW fugue_sess_view AS SELECT v FROM fugue_sess_it; \
         DROP TABLE IF EXISTS fugue_sess_trig; \
         CREATE TABLE fugue_sess_trig (v int); \
         CREATE OR REPLACE FUNCTION fugue_sess_boom() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'boom'; END $$; \
         CREATE TRIGGER fugue_sess_bt BEFORE INSERT ON fugue_sess_trig FOR EACH STATEMENT EXECUTE FUNCTION fugue_sess_boom()",
    ))
    .await
    .unwrap();
    for copy_sql in [
        "COPY fugue_sess_it FROM STDIN",
        "COPY fugue_sess_view FROM STDIN",
        "COPY fugue_sess_trig FROM STDIN",
        "COPY fugue_sess_it TO STDOUT",
    ] {
        let copy_res = f.db.run_query(run_in(&s1.session_id, copy_sql)).await.unwrap();
        assert_eq!(copy_res.results[0].error.as_ref().unwrap().error_code, Code::DatabaseQueryFailed, "{copy_sql}");
        let second = f.db.run_query(run_in(&s1.session_id, "SELECT 'second'")).await.unwrap();
        assert!(second.results[0].error.is_none(), "after {copy_sql}");
        assert_eq!(second.results[0].rows[0][0].text, "second", "after {copy_sql}");
        let third = f.db.run_query(run_in(&s1.session_id, "SELECT 'third'")).await.unwrap();
        assert!(third.results[0].error.is_none(), "after {copy_sql}");
        assert_eq!(third.results[0].rows[0][0].text, "third", "after {copy_sql}");
    }
    f.db.run_query(run_in(
        &s1.session_id,
        "DROP VIEW IF EXISTS fugue_sess_view; DROP TABLE IF EXISTS fugue_sess_trig; DROP FUNCTION IF EXISTS fugue_sess_boom()",
    ))
    .await
    .unwrap();

    // 4. Cell over 1 MiB (text and bytea).
    let big_text = f.db.run_query(run_in(&s1.session_id, "SELECT repeat('é', 600000)")).await.unwrap();
    let c = &big_text.results[0].rows[0][0];
    assert!(c.truncated && c.length == 1_200_000 && c.text.len() <= 64 * 1024 && c.text.starts_with('é'));

    let big_bin = f.db.run_query(run_in(&s1.session_id, "SELECT decode(repeat('ab', 600000), 'hex')")).await.unwrap();
    let bc = &big_bin.results[0].rows[0][0];
    assert_eq!((bc.kind, bc.truncated, bc.length, bc.text.len()), (DbValueKind::Binary, true, 600_000, 128));

    // 5. Cancelled pg_sleep (and next statement still works).
    let (db_c, sid) = (Arc::clone(&f.db), s1.session_id.clone());
    let sleep = tokio::spawn(async move { db_c.run_query(run_in(&sid, "SELECT pg_sleep(30)")).await });
    let poll_sql = "SELECT count(*) FROM pg_stat_activity WHERE query LIKE '%pg_sleep%' AND state = 'active' AND pid <> pg_backend_pid()";
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let active = f.db.run_query(run_in(&s2.session_id, poll_sql)).await.unwrap();
            if active.results[0].rows[0][0].int_value >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert!(f.db.cancel_query(&s1.session_id, "").await.unwrap());
    let canceled = sleep.await.unwrap().unwrap();
    assert_eq!(canceled.results[0].error.as_ref().unwrap().error_code, Code::Canceled);
    let alive = f.db.run_query(run_in(&s1.session_id, "SELECT 99")).await.unwrap();
    assert_eq!(alive.results[0].rows[0][0].int_value, 99);

    super::pg_docker_paging::run_paging_suite(f, &s1.session_id, &s2.session_id).await;
    f.db.run_query(run_in(&s1.session_id, "DROP TABLE IF EXISTS fugue_sess_it")).await.unwrap();
    f.db.close_session(&s1.session_id, "").await.unwrap();
    f.db.close_session(&s2.session_id, "").await.unwrap();
}

#[tokio::test]
#[ignore = "requires Docker: docker run --rm -d --name fugue-pg17 -e POSTGRES_PASSWORD=testpw -p 15432:5432 postgres:17 && FUGUE_TEST_PG_PORT=15432 cargo test --locked -p fugue-database pg_docker -- --ignored"]
async fn connects_to_real_postgres_17() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15432);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let d = pg_draft("real-pg17", port, SslMode::Disable, String::new());
    let input = TestInput { draft: d.clone(), secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.starts_with("17"), "unexpected version: {}", res.server_version);

    let saved = f.save(d, &pw).await.unwrap();
    let dbs = f.db.list_databases(&saved.id, "").await.unwrap();
    assert!(dbs.iter().any(|n| n == "postgres"), "expected postgres in {dbs:?}");
    run_session_suite(&f, &saved.id).await;
    f.db.close().await;
}

#[tokio::test]
#[ignore = "requires Docker PG17 with ssl=on and scram-sha-256: set FUGUE_TEST_PG_PORT, FUGUE_TEST_PG_PASSWORD, FUGUE_TEST_PG_CA and run cargo test --locked -p fugue-database connects_to_real_postgres_17_tls_scram_plus -- --ignored"]
async fn connects_to_real_postgres_17_tls_scram_plus() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15433);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let ca_path = std::env::var("FUGUE_TEST_PG_CA").unwrap();
    let f = Fixture::new().await;
    let d = pg_draft("real-pg17-tls", port, SslMode::VerifyFull, ca_path);
    let input = TestInput { draft: d.clone(), secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    assert!(res.server_version.starts_with("17"), "unexpected version: {}", res.server_version);

    let saved = f.save(d, &pw).await.unwrap();
    let dbs = f.db.list_databases(&saved.id, "").await.unwrap();
    assert!(dbs.iter().any(|n| n == "postgres"), "expected postgres in {dbs:?}");
    run_session_suite(&f, &saved.id).await;
    f.db.close().await;
}
