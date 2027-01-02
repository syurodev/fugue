//! Real PostgreSQL 17 integration tests for `ExportResult` (50,000+ rows, temp table, read-only
//! enforcement, bytea hex normalization, zero-column JSON, and session/tx recovery across errors
//! and cancels).

use std::path::Path;
use std::sync::Arc;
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

async fn export_fmt(
    f: &Fixture,
    sess: &str,
    path: &Path,
    sql: &str,
    format: ExportFormat,
) -> Result<crate::ExportOutput, fugue_platform::errcode::Error> {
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
            format,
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

async fn export_csv(f: &Fixture, sess: &str, path: &Path, sql: &str) -> Result<crate::ExportOutput, fugue_platform::errcode::Error> {
    export_fmt(f, sess, path, sql, ExportFormat::Csv).await
}

async fn assert_session_intact(f: &Fixture, sess: &str, in_tx: bool, want_uncommitted: &[i64], label: &str) {
    let tx = tokio::time::timeout(TEST_TIMEOUT, f.db.transaction_state(sess, "")).await.unwrap().unwrap();
    assert_eq!(tx.open, in_tx, "{label}: tx.open mismatch: {tx:?}");
    assert!(!tx.failed, "{label}: tx.failed is true: {tx:?}");
    let tmp = tokio::time::timeout(TEST_TIMEOUT, f.db.run_query(run_in(sess, "SELECT id, label FROM fugue_exp_tmp ORDER BY id")))
        .await
        .unwrap()
        .unwrap();
    assert!(tmp.results[0].error.is_none(), "{label}: temp read failed: {:?}", tmp.results[0].error);
    assert_eq!(tmp.results[0].rows.len(), 2, "{label}: temp table rows lost");
    let rows = tokio::time::timeout(TEST_TIMEOUT, f.db.run_query(run_in(sess, "SELECT v FROM fugue_exp_audit ORDER BY v")))
        .await
        .unwrap()
        .unwrap();
    assert!(rows.results[0].error.is_none(), "{label}: audit read failed: {:?}", rows.results[0].error);
    let got: Vec<i64> = rows.results[0].rows.iter().map(|r| r[0].int_value).collect();
    assert_eq!(got, want_uncommitted, "{label}: unexpected audit rows");
}

async fn grant_token(f: &Fixture, sess: &str, path: &Path) -> String {
    f.db.register_export_grant(ExportGrantInput {
        session_id: sess.to_owned(),
        workspace_id: String::new(),
        owner: OWNER.to_owned(),
        path: path.to_string_lossy().into_owned(),
        overwrite_allowed: true,
    })
    .await
    .unwrap()
    .token
}

async fn run_recovery_case(f: &Fixture, sess: &str, dir: &Path, in_tx: bool, want_rows: &[i64]) {
    let mode = if in_tx { "tx" } else { "idle" };

    // Writing function refused, nothing written.
    let wp = dir.join(format!("write-{mode}.csv"));
    let werr = export_csv(f, sess, &wp, "SELECT fugue_exp_write(99)").await.unwrap_err();
    assert_eq!(werr.code(), Code::DatabaseQueryFailed, "write-{mode}: {werr:?}");
    assert!(!wp.exists());
    assert_session_intact(f, sess, in_tx, want_rows, &format!("write-{mode}")).await;

    // Cell > 16 MiB refused.
    let bp = dir.join(format!("big-{mode}.csv"));
    let berr = export_csv(f, sess, &bp, "SELECT repeat('x', 16777217)").await.unwrap_err();
    assert_eq!(berr.code(), Code::DatabaseExportTooLarge, "big-{mode}: {berr:?}");
    assert!(!bp.exists());
    assert_session_intact(f, sess, in_tx, want_rows, &format!("big-{mode}")).await;

    // Mid-stream server error.
    let ep = dir.join(format!("err-{mode}.csv"));
    let eerr = export_csv(f, sess, &ep, "SELECT 1 / (g - 2) FROM generate_series(1, 3) AS g").await.unwrap_err();
    assert_eq!(eerr.code(), Code::DatabaseQueryFailed, "err-{mode}: {eerr:?}");
    assert!(!ep.exists());
    assert_session_intact(f, sess, in_tx, want_rows, &format!("err-{mode}")).await;

    // CancelQuery.
    let cp = dir.join(format!("cancel-{mode}.csv"));
    let ctok = grant_token(f, sess, &cp).await;
    let db = Arc::clone(&f.db);
    let s = sess.to_owned();
    let task = tokio::spawn(async move {
        db.export_result(ExportInput {
            session_id: s,
            workspace_id: String::new(),
            sql: "SELECT pg_sleep(10)".to_owned(),
            format: ExportFormat::Csv,
            grant_token: ctok,
            owner: OWNER.to_owned(),
            overwrite: true,
            omit_header: false,
            schema: String::new(),
            table: String::new(),
        })
        .await
    });
    tokio::time::timeout(TEST_TIMEOUT, async {
        while !f.db.transaction_state(sess, "").await.unwrap().running {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(tokio::time::timeout(TEST_TIMEOUT, f.db.cancel_query(sess, "")).await.unwrap().unwrap());
    let cerr = tokio::time::timeout(TEST_TIMEOUT, task).await.unwrap().unwrap().unwrap_err();
    assert!(matches!(cerr.code(), Code::Canceled), "cancel-{mode}: {cerr:?}");
    assert!(!cp.exists());
    assert_session_intact(f, sess, in_tx, want_rows, &format!("cancel-{mode}")).await;

    // Dropped call.
    let dp = dir.join(format!("drop-{mode}.csv"));
    let dtok = grant_token(f, sess, &dp).await;
    {
        let fut = f.db.export_result(ExportInput {
            session_id: sess.to_owned(),
            workspace_id: String::new(),
            sql: "SELECT pg_sleep(10)".to_owned(),
            format: ExportFormat::Csv,
            grant_token: dtok,
            owner: OWNER.to_owned(),
            overwrite: true,
            omit_header: false,
            schema: String::new(),
            table: String::new(),
        });
        tokio::pin!(fut);
        tokio::select! {
            _ = &mut fut => panic!("sleep export ended early"),
            () = tokio::time::sleep(Duration::from_millis(150)) => {}
        }
    }
    tokio::time::timeout(TEST_TIMEOUT, async {
        while f.db.transaction_state(sess, "").await.unwrap().running {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!dp.exists());
    assert_session_intact(f, sess, in_tx, want_rows, &format!("drop-{mode}")).await;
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

    // 3. Zero-column result produces valid JSON.
    let zero_path = dir.join("zero.json");
    let zero_out = export_fmt(&f, &sess, &zero_path, "SELECT FROM generate_series(1, 3)", ExportFormat::Json).await.unwrap();
    assert_eq!(zero_out.rows, 3);
    assert_eq!(std::fs::read_to_string(&zero_path).unwrap(), "[\n{},\n{},\n{}\n]\n");

    // 4. bytea_output = 'escape' still exports lowercase hex and restores user setting.
    f.db.run_query(run_in(&sess, "SET bytea_output = 'escape'")).await.unwrap();
    let bin_path = dir.join("bin.csv");
    let bin_out = export_csv(&f, &sess, &bin_path, "SELECT '\\xdeadbeef'::bytea AS b").await.unwrap();
    assert_eq!(bin_out.rows, 1);
    assert_eq!(std::fs::read_to_string(&bin_path).unwrap(), "b\ndeadbeef\n");
    let mode_res = f.db.run_query(run_in(&sess, "SHOW bytea_output")).await.unwrap();
    assert_eq!(mode_res.results[0].rows[0][0].text, "escape");

    // 5. All failure recovery paths when idle.
    run_recovery_case(&f, &sess, &dir, false, &[]).await;

    // 6. All failure recovery paths inside an active user transaction with uncommitted row.
    f.db.run_query(run_in(&sess, "BEGIN; INSERT INTO fugue_exp_audit VALUES (10)")).await.unwrap();
    run_recovery_case(&f, &sess, &dir, true, &[10]).await;
    f.db.run_query(run_in(&sess, "INSERT INTO fugue_exp_audit VALUES (30); COMMIT")).await.unwrap();
    let rows = f.db.run_query(run_in(&sess, "SELECT v FROM fugue_exp_audit ORDER BY v")).await.unwrap();
    let got: Vec<i64> = rows.results[0].rows.iter().map(|r| r[0].int_value).collect();
    assert_eq!(got, vec![10, 30]);

    f.db.run_query(run_in(&sess, "DROP FUNCTION fugue_exp_write(int); DROP TABLE fugue_exp_audit")).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}
