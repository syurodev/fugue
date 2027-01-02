//! Real PostgreSQL 17 integration tests for `ExportResult` (50,000+ rows, temp table, read-only
//! enforcement both idle and inside an active user transaction).

use std::path::Path;
use std::time::Duration;

use fugue_platform::errcode::Code;

use super::{draft, Fixture};
use crate::{Auth, ExportFormat, ExportGrantInput, ExportInput, RunInput, SslChoice, SslMode};

const TEST_TIMEOUT: Duration = Duration::from_secs(30);
const OWNER: &str = "conn-docker";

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

async fn export_csv(f: &Fixture, sess: &str, path: &Path, sql: &str) -> Result<crate::ExportOutput, fugue_platform::errcode::Error> {
    let g =
        f.db.register_export_grant(ExportGrantInput {
            session_id: sess.to_owned(),
            workspace_id: String::new(),
            owner: OWNER.to_owned(),
            path: path.to_string_lossy().into_owned(),
            overwrite_allowed: true,
        })
        .await?;
    tokio::time::timeout(
        TEST_TIMEOUT,
        f.db.export_result(ExportInput {
            session_id: sess.to_owned(),
            workspace_id: String::new(),
            sql: sql.to_owned(),
            format: ExportFormat::Csv,
            grant_token: g.token,
            owner: OWNER.to_owned(),
            overwrite: true,
            omit_header: false,
            schema: String::new(),
            table: String::new(),
        }),
    )
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires Docker PG17: FUGUE_TEST_PG_PORT=15437 FUGUE_TEST_PG_PASSWORD=testpw cargo test --locked -p fugue-database pg_docker_export -- --ignored"]
async fn pg_docker_export_large_temp_and_read_only() {
    let port: u16 = std::env::var("FUGUE_TEST_PG_PORT").unwrap_or_else(|_| "15432".to_owned()).parse().unwrap();
    let pw = std::env::var("FUGUE_TEST_PG_PASSWORD").unwrap_or_else(|_| "testpw".to_owned());
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("real-pg17-export", port), &pw).await.unwrap();
    let sess = f.db.open_session(&conn.id, "", "").await.unwrap().session_id;
    let dir = std::env::temp_dir().join(format!("fugue-pg17-export-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Setup audit table, writing function, and session TEMP table.
    let setup = "\
        DROP TABLE IF EXISTS fugue_exp_audit; \
        CREATE TABLE fugue_exp_audit (v int); \
        CREATE OR REPLACE FUNCTION fugue_exp_write(x int) RETURNS int LANGUAGE plpgsql AS \
            $$ BEGIN INSERT INTO fugue_exp_audit VALUES (x); RETURN x; END $$; \
        CREATE TEMP TABLE fugue_exp_tmp (id int, label text); \
        INSERT INTO fugue_exp_tmp VALUES (1, 'alpha'), (2, 'beta')";
    f.db.run_query(run_in(&sess, setup)).await.unwrap();

    // 1. Over 50,000 rows (no 50,000 cap).
    let many_path = dir.join("many.csv");
    let many_out = export_csv(&f, &sess, &many_path, "SELECT g AS id FROM generate_series(1, 55000) AS g").await.unwrap();
    assert_eq!(many_out.rows, 55_000);
    assert_eq!(std::fs::read_to_string(&many_path).unwrap().lines().count(), 55_001);

    // 2. Session TEMP table is visible.
    let tmp_path = dir.join("tmp.csv");
    let tmp_out = export_csv(&f, &sess, &tmp_path, "SELECT id, label FROM fugue_exp_tmp ORDER BY id").await.unwrap();
    assert_eq!(tmp_out.rows, 2);
    assert_eq!(std::fs::read_to_string(&tmp_path).unwrap(), "id,label\n1,alpha\n2,beta\n");

    // 3. Writing function is refused when idle and writes nothing.
    let w1_path = dir.join("w1.csv");
    let w1_err = export_csv(&f, &sess, &w1_path, "SELECT fugue_exp_write(1)").await.unwrap_err();
    assert_eq!(w1_err.code(), Code::DatabaseQueryFailed);
    assert!(!w1_path.exists());
    let c1 = f.db.run_query(run_in(&sess, "SELECT count(*) FROM fugue_exp_audit")).await.unwrap();
    assert_eq!(c1.results[0].rows[0][0].int_value, 0);

    // 4. Inside an active user transaction: writing function is refused and writes nothing,
    //    while prior and subsequent writes commit cleanly.
    f.db.run_query(run_in(&sess, "BEGIN; INSERT INTO fugue_exp_audit VALUES (10)")).await.unwrap();
    let w2_path = dir.join("w2.csv");
    let w2_err = export_csv(&f, &sess, &w2_path, "SELECT fugue_exp_write(20)").await.unwrap_err();
    assert_eq!(w2_err.code(), Code::DatabaseQueryFailed);
    assert!(!w2_path.exists());
    let tx = f.db.transaction_state(&sess, "").await.unwrap();
    assert!(tx.open && !tx.failed);
    f.db.run_query(run_in(&sess, "INSERT INTO fugue_exp_audit VALUES (30); COMMIT")).await.unwrap();

    let rows = f.db.run_query(run_in(&sess, "SELECT v FROM fugue_exp_audit ORDER BY v")).await.unwrap();
    let got: Vec<i64> = rows.results[0].rows.iter().map(|r| r[0].int_value).collect();
    assert_eq!(got, vec![10, 30]);

    f.db.run_query(run_in(&sess, "DROP FUNCTION fugue_exp_write(int); DROP TABLE fugue_exp_audit")).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
