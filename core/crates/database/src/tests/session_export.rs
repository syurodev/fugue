//! End-to-end fake PostgreSQL tests for `ExportResult` validation, read-only wrappers,
//! cleanup on cell/server/cancel/drop failures, busy/untrusted sessions, and no history entry.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{draft, Fixture, CANARY};
use crate::{
    Auth, Draft, ExportFormat, ExportGrantInput, ExportInput, RunInput, SaveInput, SaveMode, SslChoice, SslMode, MAX_EXPORT_CELL_BYTES,
    MAX_SQL_BYTES,
};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER: &str = "conn-1";

fn pg_draft(name: &str, port: u16) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.database = "shop".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fugue-export-run-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn assert_dir_empty(dir: &Path) {
    let items: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(items.is_empty(), "leftover files in dir: {items:?}");
}

async fn setup(cfg: ExtConfig) -> (Fixture, FakePgExt, String, String) {
    let f = Fixture::locked(None);
    f.unlock().await;
    let pg = FakePgExt::start(cfg).await;
    let conn = f.db.save(SaveInput { draft: pg_draft("exp", pg.addr.port()), ..Default::default() }).await.unwrap();
    let sess = tokio::time::timeout(TEST_TIMEOUT, f.db.open_session(&conn.id, "", "")).await.unwrap().unwrap();
    (f, pg, conn.id, sess.session_id)
}

async fn grant(f: &Fixture, sess: &str, path: &Path) -> String {
    let req = ExportGrantInput {
        session_id: sess.to_owned(),
        workspace_id: String::new(),
        owner: OWNER.to_owned(),
        path: path.to_string_lossy().into_owned(),
        overwrite_allowed: false,
    };
    f.db.register_export_grant(req).await.unwrap().token
}

fn req(sess: &str, token: &str, sql: &str, format: ExportFormat) -> ExportInput {
    ExportInput {
        session_id: sess.to_owned(),
        workspace_id: String::new(),
        sql: sql.to_owned(),
        format,
        grant_token: token.to_owned(),
        owner: OWNER.to_owned(),
        overwrite: false,
        omit_header: false,
        schema: String::new(),
        table: String::new(),
    }
}

#[tokio::test]
async fn pre_spend_validation_keeps_grant_alive() {
    let cfg = ExtConfig::new(|_| ExtAction::Rows {
        cols: vec![ExtCol { name: "x".to_owned(), oid: 23 }],
        rows: vec![vec![Some(b"1".to_vec())]],
        notices: Vec::new(),
        tag: "SELECT 1".to_owned(),
    });
    let (f, _pg, _cid, sess) = setup(cfg).await;
    let dir = temp_dir("prespend");
    let path = dir.join("out.csv");
    let tok = grant(&f, &sess, &path).await;

    assert_eq!(
        f.db.export_result(req(&sess, &tok, &"a".repeat(MAX_SQL_BYTES + 1), ExportFormat::Csv)).await.unwrap_err().code(),
        Code::DatabaseSQLTooLarge
    );
    for bad_sql in ["DELETE FROM t", "SELECT 1; SELECT 2", "SELECT * INTO x FROM t", ""] {
        assert_eq!(f.db.export_result(req(&sess, &tok, bad_sql, ExportFormat::Csv)).await.unwrap_err().code(), Code::DatabaseExportInvalid);
    }
    assert_eq!(
        f.db.export_result(req(&sess, &tok, "SELECT 1", ExportFormat::Unspecified)).await.unwrap_err().code(),
        Code::DatabaseExportInvalid
    );
    let mut omit_json = req(&sess, &tok, "SELECT 1", ExportFormat::Json);
    omit_json.omit_header = true;
    assert_eq!(f.db.export_result(omit_json).await.unwrap_err().code(), Code::DatabaseExportInvalid);
    assert_eq!(f.db.export_result(req(&sess, &tok, "SELECT 1", ExportFormat::Sql)).await.unwrap_err().code(), Code::DatabaseExportInvalid);
    let mut bad_tbl = req(&sess, &tok, "SELECT 1", ExportFormat::Sql);
    bad_tbl.table = "a\0b".to_owned();
    assert_eq!(f.db.export_result(bad_tbl).await.unwrap_err().code(), Code::DatabaseExportInvalid);

    // Grant was not spent by any of the invalid requests.
    assert_eq!(f.db.grants.live_count(), 1);
    let out =
        tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(req(&sess, &tok, "SELECT 1", ExportFormat::Csv))).await.unwrap().unwrap();
    assert_eq!(out.rows, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn read_only_wrapper_idle_and_inside_transaction_and_no_history() {
    let cfg = ExtConfig::new(|sql| {
        if sql == "SELECT 1" {
            ExtAction::Rows {
                cols: vec![ExtCol { name: "x".to_owned(), oid: 23 }],
                rows: vec![vec![Some(b"42".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    let (f, pg, cid, sess) = setup(cfg).await;
    let dir = temp_dir("rowrap");

    // Idle session: BEGIN READ ONLY -> SELECT 1 -> ROLLBACK.
    let tok1 = grant(&f, &sess, &dir.join("idle.csv")).await;
    let out1 =
        tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(req(&sess, &tok1, "SELECT 1", ExportFormat::Csv))).await.unwrap().unwrap();
    assert_eq!(out1.rows, 1);
    assert!(!f.db.transaction_state(&sess, "").await.unwrap().open);
    let q1 = pg.obs.lock().unwrap().queries.clone();
    assert_eq!(q1, vec!["BEGIN READ ONLY", "SET LOCAL bytea_output = 'hex'", "SELECT 1", "ROLLBACK"]);
    assert!(f.db.list_history(&cid, "", "", 10).await.unwrap().is_empty());

    // Open user transaction: SAVEPOINT -> SET TRANSACTION READ ONLY -> SELECT 1 -> ROLLBACK TO -> RELEASE.
    f.db.run_query(RunInput {
        session_id: sess.clone(),
        workspace_id: String::new(),
        sql: "BEGIN".to_owned(),
        page_rows: 0,
        acknowledged_warning: false,
    })
    .await
    .unwrap();
    assert!(f.db.transaction_state(&sess, "").await.unwrap().open);
    pg.obs.lock().unwrap().queries.clear();

    let tok2 = grant(&f, &sess, &dir.join("intx.csv")).await;
    let out2 =
        tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(req(&sess, &tok2, "SELECT 1", ExportFormat::Csv))).await.unwrap().unwrap();
    assert_eq!(out2.rows, 1);
    let tx_after = f.db.transaction_state(&sess, "").await.unwrap();
    assert!(tx_after.open && !tx_after.failed);
    let q2 = pg.obs.lock().unwrap().queries.clone();
    assert_eq!(
        q2,
        vec![
            "SAVEPOINT fugue_export",
            "SET TRANSACTION READ ONLY",
            "SET LOCAL bytea_output = 'hex'",
            "SELECT 1",
            "ROLLBACK TO SAVEPOINT fugue_export",
            "RELEASE SAVEPOINT fugue_export"
        ]
    );
    // Outer transaction stays usable.
    f.db.commit(&sess, "").await.unwrap();
    assert!(!f.db.transaction_state(&sess, "").await.unwrap().open);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cell_too_large_server_error_cancel_and_drop_leave_no_file() {
    let dir = temp_dir("failures");

    // 1. Cell > 16 MiB.
    let cfg_big = ExtConfig::new(|sql| {
        if sql == "SELECT big" {
            ExtAction::HugeCell { oid: 25, prefix: b"head".to_vec(), total_bytes: MAX_EXPORT_CELL_BYTES + 1, fill: b'x' }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    let (f1, _pg1, _cid1, sess1) = setup(cfg_big).await;
    let tok1 = grant(&f1, &sess1, &dir.join("big.csv")).await;
    let err = tokio::time::timeout(TEST_TIMEOUT, f1.db.export_result(req(&sess1, &tok1, "SELECT big", ExportFormat::Csv)))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(err.code(), Code::DatabaseExportTooLarge);
    assert_dir_empty(&dir);

    // 2. Server error mid-stream (password scrubbed, tx still usable).
    let mut cfg_err = ExtConfig::new(|sql| {
        if sql == "SELECT bad" {
            ExtAction::Portal {
                cols: vec![ExtCol { name: "x".to_owned(), oid: 25 }],
                rows: vec![vec![Some(b"r1".to_vec())], vec![Some(b"r2".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
                error_at_row: Some((1, "42P01".to_owned(), format!("boom {CANARY}"))),
                wait_cancel_at_row: None,
            }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    cfg_err.md5_auth = Some(("app".to_owned(), CANARY.to_owned()));
    let f2 = Fixture::locked(None);
    f2.unlock().await;
    let pg2 = FakePgExt::start(cfg_err).await;
    let mut d2 = pg_draft("exp-pw", pg2.addr.port());
    d2.settings.user = "app".to_owned();
    d2.auth = Some(Auth::UserPassword);
    d2.save_mode = Some(SaveMode::UntilRestart);
    let conn2 = f2.save(d2, CANARY).await.unwrap();
    let sess2 = tokio::time::timeout(TEST_TIMEOUT, f2.db.open_session(&conn2.id, "", "")).await.unwrap().unwrap().session_id;
    let tok2 = grant(&f2, &sess2, &dir.join("err.csv")).await;
    let err2 = tokio::time::timeout(TEST_TIMEOUT, f2.db.export_result(req(&sess2, &tok2, "SELECT bad", ExportFormat::Csv)))
        .await
        .unwrap()
        .unwrap_err();
    assert_eq!(err2.code(), Code::DatabaseQueryFailed);
    assert!(!err2.message().contains(CANARY));
    assert_dir_empty(&dir);

    // 3. CancelQuery mid-stream leaves no file and no temp file.
    let cancel_seen = Arc::new(Notify::new());
    let slow_started = Arc::new(Notify::new());
    let slow_started_cb = Arc::clone(&slow_started);
    let mut cfg_c = ExtConfig::new(move |sql| {
        if sql == "SELECT slow" {
            slow_started_cb.notify_one();
            ExtAction::Portal {
                cols: vec![ExtCol { name: "x".to_owned(), oid: 25 }],
                rows: vec![vec![Some(b"r1".to_vec())], vec![Some(b"r2".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 2".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: Some(1),
            }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    cfg_c.cancel_seen = Some(Arc::clone(&cancel_seen));
    let (f3, _pg3, _cid3, sess3) = setup(cfg_c).await;
    let tok3 = grant(&f3, &sess3, &dir.join("cancel.csv")).await;
    let cancel_wait = cancel_seen.notified();
    tokio::pin!(cancel_wait);
    cancel_wait.as_mut().enable();
    let db3 = Arc::clone(&f3.db);
    let s3 = sess3.clone();
    let task = tokio::spawn(async move { db3.export_result(req(&s3, &tok3, "SELECT slow", ExportFormat::Csv)).await });
    tokio::time::timeout(TEST_TIMEOUT, slow_started.notified()).await.unwrap();
    assert!(tokio::time::timeout(TEST_TIMEOUT, f3.db.cancel_query(&sess3, "")).await.unwrap().unwrap());
    tokio::time::timeout(TEST_TIMEOUT, cancel_wait).await.unwrap();
    let err3 = tokio::time::timeout(TEST_TIMEOUT, task).await.unwrap().unwrap().unwrap_err();
    assert_eq!(err3.code(), Code::Canceled);
    assert_dir_empty(&dir);

    // 4. Dropped future mid-stream sends cancel and leaves no file.
    let cancel_seen2 = Arc::new(Notify::new());
    let drop_started = Arc::new(Notify::new());
    let drop_started_cb = Arc::clone(&drop_started);
    let mut cfg_d = ExtConfig::new(move |sql| {
        if sql == "SELECT drop" {
            drop_started_cb.notify_one();
            ExtAction::Portal {
                cols: vec![ExtCol { name: "x".to_owned(), oid: 25 }],
                rows: vec![vec![Some(b"r1".to_vec())], vec![Some(b"r2".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 2".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: Some(1),
            }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    cfg_d.cancel_seen = Some(Arc::clone(&cancel_seen2));
    let (f4, _pg4, _cid4, sess4) = setup(cfg_d).await;
    let tok4 = grant(&f4, &sess4, &dir.join("drop.csv")).await;
    let cancel_wait2 = cancel_seen2.notified();
    tokio::pin!(cancel_wait2);
    cancel_wait2.as_mut().enable();
    {
        let fut = f4.db.export_result(req(&sess4, &tok4, "SELECT drop", ExportFormat::Csv));
        tokio::pin!(fut);
        tokio::select! {
            _ = &mut fut => panic!("export finished early"),
            () = drop_started.notified() => {}
        }
    }
    tokio::time::timeout(TEST_TIMEOUT, cancel_wait2).await.unwrap();
    tokio::time::timeout(TEST_TIMEOUT, async {
        while matches!(f4.db.transaction_state(&sess4, "").await, Ok(st) if st.running) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_dir_empty(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn untrusted_and_busy_sessions_refuse_export() {
    let mut cfg_u = ExtConfig::new(|_| ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() });
    cfg_u.client_encoding = "LATIN1".to_owned();
    let (fu, _pgu, _cidu, sessu) = setup(cfg_u).await;
    let dir = temp_dir("guard");
    let tok = grant(&fu, &sessu, &dir.join("u.csv")).await;
    assert_eq!(
        fu.db.export_result(req(&sessu, &tok, "SELECT 1", ExportFormat::Csv)).await.unwrap_err().code(),
        Code::DatabaseInvalidFilter
    );

    let started = Arc::new(Notify::new());
    let mut cfg_b = ExtConfig::new(|sql| {
        if sql == "SELECT hold" {
            ExtAction::WaitCancel
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    cfg_b.query_started = Some(Arc::clone(&started));
    let (fb, _pgb, _cidb, sessb) = setup(cfg_b).await;
    let tokb = grant(&fb, &sessb, &dir.join("b.csv")).await;
    let dbb = Arc::clone(&fb.db);
    let sb = sessb.clone();
    let hold_task = tokio::spawn(async move {
        dbb.run_query(RunInput {
            session_id: sb,
            workspace_id: String::new(),
            sql: "SELECT hold".to_owned(),
            page_rows: 0,
            acknowledged_warning: false,
        })
        .await
    });
    tokio::time::timeout(TEST_TIMEOUT, started.notified()).await.unwrap();
    assert_eq!(fb.db.export_result(req(&sessb, &tokb, "SELECT 1", ExportFormat::Csv)).await.unwrap_err().code(), Code::DatabaseSessionBusy);
    assert!(fb.db.cancel_query(&sessb, "").await.unwrap());
    let _ = tokio::time::timeout(TEST_TIMEOUT, hold_task).await.unwrap();
    assert_dir_empty(&dir);
    let _ = std::fs::remove_dir_all(&dir);
}
