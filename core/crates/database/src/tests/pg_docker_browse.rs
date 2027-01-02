//! Real PostgreSQL 17 integration tests for `BrowseTable` (FK jump) and `CountRows` (`BEGIN READ ONLY`).

use std::sync::Arc;

use fugue_platform::errcode::Code;
use tokio_util::sync::CancellationToken;

use super::{draft, secret, Fixture};
use crate::{Auth, BrowseInput, CountInput, DbValueKind, FkJump, RunInput, Secrets, SslChoice, SslMode, TestInput};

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

async fn run_browse_and_count_suite(f: &Fixture, conn_id: &str) {
    let s1 = f.db.open_session(conn_id, "", "").await.unwrap();
    let setup = "\
        DROP TABLE IF EXISTS fugue_bc_child; \
        DROP TABLE IF EXISTS fugue_bc_parent; \
        DROP TABLE IF EXISTS fugue_bc_audit; \
        CREATE TABLE fugue_bc_parent (id int NOT NULL, tag text NOT NULL, tok bytea NOT NULL, PRIMARY KEY (id, tag, tok)); \
        CREATE TABLE fugue_bc_child (cid int PRIMARY KEY, pid int NOT NULL, ptag text NOT NULL, ptok bytea NOT NULL, \
            CONSTRAINT fk_bc_parent FOREIGN KEY (pid, ptag, ptok) REFERENCES fugue_bc_parent (id, tag, tok)); \
        CREATE TABLE fugue_bc_audit (x int); \
        INSERT INTO fugue_bc_parent VALUES (1, 'O''Brien', '\\xdeadbeef'::bytea), (2, 'other', '\\x0102'::bytea); \
        INSERT INTO fugue_bc_child VALUES (10, 1, 'O''Brien', '\\xdeadbeef'::bytea), (11, 2, 'other', '\\x0102'::bytea); \
        CREATE OR REPLACE FUNCTION fugue_bc_write(v int) RETURNS boolean LANGUAGE plpgsql AS \
            $$ BEGIN INSERT INTO fugue_bc_audit VALUES (v); RETURN true; END $$";
    f.db.run_query(run_in(&s1.session_id, setup)).await.unwrap();

    // Browse child with cursor and fetch_page.
    let child =
        f.db.browse_table(BrowseInput {
            session_id: s1.session_id.clone(),
            workspace_id: String::new(),
            schema: "public".to_owned(),
            table: "fugue_bc_child".to_owned(),
            filter: String::new(),
            sort_column_index: Some(0),
            sort_desc: false,
            page_rows: 1,
            acknowledged_warning: false,
            fk_jump: None,
        })
        .await
        .unwrap();
    assert!(child.result.has_more);
    assert_eq!(child.result.rows.len(), 1);
    assert!(!child.no_backslash_escapes);
    let fk_vals = vec![child.result.rows[0][1].clone(), child.result.rows[0][2].clone(), child.result.rows[0][3].clone()];

    // CountRows runs on its own connection while the browse cursor stays open.
    let cnt =
        f.db.count_rows(CountInput {
            session_id: s1.session_id.clone(),
            workspace_id: String::new(),
            schema: "public".to_owned(),
            table: "fugue_bc_child".to_owned(),
            filter: "cid >= 10 -- trailing comment".to_owned(),
        })
        .await
        .unwrap();
    assert!(cnt.error.is_none(), "unexpected count error: {:?}", cnt.error);
    assert_eq!(cnt.rows, 2);

    // The browse cursor is still usable after CountRows.
    let page2 = f.db.fetch_page(&s1.session_id, "", &child.query_id, 1).await.unwrap();
    assert_eq!(page2.rows.len(), 1);
    assert!(!page2.has_more);

    // CountRows runs inside BEGIN READ ONLY: a filter calling a writing function fails in response.error.
    let write_cnt =
        f.db.count_rows(CountInput {
            session_id: s1.session_id.clone(),
            workspace_id: String::new(),
            schema: "public".to_owned(),
            table: "fugue_bc_child".to_owned(),
            filter: "fugue_bc_write(cid)".to_owned(),
        })
        .await
        .unwrap();
    let err = write_cnt.error.unwrap();
    assert_eq!(err.error_code, Code::DatabaseQueryFailed);
    assert_eq!(err.sql_state, "25006");
    let audit = f.db.run_query(run_in(&s1.session_id, "SELECT count(*) FROM fugue_bc_audit")).await.unwrap();
    assert_eq!(audit.results[0].rows[0][0].int_value, 0);

    // FK jump binds parameters in text format (including single quote and \x bytea) and finds the parent row.
    let jumped = Arc::clone(&f.db)
        .browse_table(BrowseInput {
            session_id: s1.session_id.clone(),
            workspace_id: String::new(),
            schema: "public".to_owned(),
            table: "fugue_bc_parent".to_owned(),
            filter: String::new(),
            sort_column_index: None,
            sort_desc: false,
            page_rows: 10,
            acknowledged_warning: false,
            fk_jump: Some(FkJump {
                source_schema: "public".to_owned(),
                source_table: "fugue_bc_child".to_owned(),
                foreign_key: "fk_bc_parent".to_owned(),
                values: fk_vals,
            }),
        })
        .await
        .unwrap();
    assert_eq!(jumped.applied_filter, "\"id\" = '1' AND \"tag\" = 'O''Brien' AND \"tok\" = '\\xdeadbeef'");
    assert_eq!(jumped.result.rows.len(), 1);
    assert_eq!((jumped.result.rows[0][0].kind, jumped.result.rows[0][0].int_value), (DbValueKind::Int, 1));
    assert_eq!(jumped.result.rows[0][1].text, "O'Brien");
    assert_eq!(jumped.result.rows[0][2].text, "deadbeef");

    f.db.run_query(run_in(
        &s1.session_id,
        "DROP TABLE IF EXISTS fugue_bc_child; DROP TABLE IF EXISTS fugue_bc_parent; \
         DROP TABLE IF EXISTS fugue_bc_audit; DROP FUNCTION IF EXISTS fugue_bc_write(int)",
    ))
    .await
    .unwrap();
    f.db.close_session(&s1.session_id, "").await.unwrap();
}

#[tokio::test]
#[ignore = "requires Docker PG17: FUGUE_TEST_PG_PORT=15432 cargo test --locked -p fugue-database pg_docker_browse -- --ignored"]
async fn browse_and_count_against_real_postgres_17() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(15432);
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let d = pg_draft("real-pg17-browse", port);
    let input = TestInput { draft: d.clone(), secrets: Secrets { password: secret(&pw), ..Secrets::default() }, ..TestInput::default() };
    let res = f.db.test_connection(input, CancellationToken::new(), |_| {}).await.unwrap();
    assert!(res.ok, "expected ok, got: {:?}", res.failed);
    let saved = f.save(d, &pw).await.unwrap();
    run_browse_and_count_suite(&f, &saved.id).await;
    f.db.close().await;
}
