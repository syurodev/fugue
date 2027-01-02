//! Recovery tests proving the user's session and transaction stay intact and usable across
//! every export failure path (idle and inside a transaction), plus cancel during wrapper entry
//! and zero-column JSON output.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{draft, Fixture};
use crate::{
    Auth, Draft, ExportFormat, ExportGrantInput, ExportInput, RunInput, SaveInput, SaveMode, SslChoice, SslMode, MAX_EXPORT_CELL_BYTES,
    MAX_EXPORT_ROW_FRAME_BYTES,
};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER: &str = "conn-rec";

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
    let dir = std::env::temp_dir().join(format!("fugue-export-rec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn assert_dir_empty(dir: &Path) {
    let items: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(items.is_empty(), "leftover files in dir: {items:?}");
}

async fn setup(cfg: ExtConfig) -> (Fixture, FakePgExt, String) {
    let f = Fixture::locked(None);
    f.unlock().await;
    let pg = FakePgExt::start(cfg).await;
    let conn = f.db.save(SaveInput { draft: pg_draft("exp-rec", pg.addr.port()), ..Default::default() }).await.unwrap();
    let sess = tokio::time::timeout(TEST_TIMEOUT, f.db.open_session(&conn.id, "", "")).await.unwrap().unwrap().session_id;
    (f, pg, sess)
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

fn run_in(sess: &str, sql: &str) -> RunInput {
    RunInput { session_id: sess.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows: 0, acknowledged_warning: false }
}

async fn verify_alive(f: &Fixture, sess: &str, in_tx: bool, label: &str) {
    let st = tokio::time::timeout(TEST_TIMEOUT, f.db.transaction_state(sess, "")).await.unwrap().unwrap();
    assert_eq!(st.open, in_tx, "{label}: tx open mismatch: {st:?}");
    assert!(!st.failed, "{label}: tx failed: {st:?}");
    let ping = tokio::time::timeout(TEST_TIMEOUT, f.db.run_query(run_in(sess, "SELECT ping"))).await.unwrap().unwrap();
    assert!(ping.results[0].error.is_none(), "{label}: ping error: {:?}", ping.results[0].error);
    if in_tx {
        let after = tokio::time::timeout(TEST_TIMEOUT, f.db.commit(sess, "")).await.unwrap().unwrap();
        assert!(!after.open, "{label}: commit left tx open: {after:?}");
    }
}

fn ok_rows() -> ExtAction {
    ExtAction::Rows {
        cols: vec![ExtCol { name: "ok".to_owned(), oid: 23 }],
        rows: vec![vec![Some(b"1".to_vec())]],
        notices: Vec::new(),
        tag: "SELECT 1".to_owned(),
    }
}

#[tokio::test]
async fn session_and_tx_survive_every_export_failure() {
    for in_tx in [false, true] {
        let mode = if in_tx { "tx" } else { "idle" };

        // 1. CancelQuery
        let cancel_seen = Arc::new(Notify::new());
        let started = Arc::new(Notify::new());
        let started_cb = Arc::clone(&started);
        let mut cfg = ExtConfig::new(move |sql| match sql {
            "SELECT slow" => {
                started_cb.notify_one();
                ExtAction::Portal {
                    cols: vec![ExtCol { name: "x".to_owned(), oid: 25 }],
                    rows: vec![vec![Some(b"r1".to_vec())], vec![Some(b"r2".to_vec())]],
                    notices: Vec::new(),
                    tag: "SELECT 2".to_owned(),
                    error_at_row: None,
                    wait_cancel_at_row: Some(1),
                }
            }
            "SELECT ping" => ok_rows(),
            _ => ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() },
        });
        cfg.cancel_seen = Some(Arc::clone(&cancel_seen));
        let (f, _pg, sess) = setup(cfg).await;
        if in_tx {
            f.db.run_query(run_in(&sess, "BEGIN")).await.unwrap();
        }
        let dir = temp_dir(&format!("cancel-{mode}"));
        let tok = grant(&f, &sess, &dir.join("out.csv")).await;
        let cw = cancel_seen.notified();
        tokio::pin!(cw);
        cw.as_mut().enable();
        let db = Arc::clone(&f.db);
        let s = sess.clone();
        let task = tokio::spawn(async move { db.export_result(req(&s, &tok, "SELECT slow", ExportFormat::Csv)).await });
        tokio::time::timeout(TEST_TIMEOUT, started.notified()).await.unwrap();
        assert!(tokio::time::timeout(TEST_TIMEOUT, f.db.cancel_query(&sess, "")).await.unwrap().unwrap());
        tokio::time::timeout(TEST_TIMEOUT, cw).await.unwrap();
        assert_eq!(tokio::time::timeout(TEST_TIMEOUT, task).await.unwrap().unwrap().unwrap_err().code(), Code::Canceled);
        assert_dir_empty(&dir);
        verify_alive(&f, &sess, in_tx, &format!("cancel-{mode}")).await;
        let _ = std::fs::remove_dir_all(&dir);

        // 2. Dropped call
        let cancel_seen2 = Arc::new(Notify::new());
        let started2 = Arc::new(Notify::new());
        let started2_cb = Arc::clone(&started2);
        let mut cfg2 = ExtConfig::new(move |sql| match sql {
            "SELECT drop" => {
                started2_cb.notify_one();
                ExtAction::Portal {
                    cols: vec![ExtCol { name: "x".to_owned(), oid: 25 }],
                    rows: vec![vec![Some(b"r1".to_vec())], vec![Some(b"r2".to_vec())]],
                    notices: Vec::new(),
                    tag: "SELECT 2".to_owned(),
                    error_at_row: None,
                    wait_cancel_at_row: Some(1),
                }
            }
            "SELECT ping" => ok_rows(),
            _ => ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() },
        });
        cfg2.cancel_seen = Some(Arc::clone(&cancel_seen2));
        let (f2, _pg2, sess2) = setup(cfg2).await;
        if in_tx {
            f2.db.run_query(run_in(&sess2, "BEGIN")).await.unwrap();
        }
        let dir2 = temp_dir(&format!("drop-{mode}"));
        let tok2 = grant(&f2, &sess2, &dir2.join("out.csv")).await;
        let cw2 = cancel_seen2.notified();
        tokio::pin!(cw2);
        cw2.as_mut().enable();
        {
            let fut = f2.db.export_result(req(&sess2, &tok2, "SELECT drop", ExportFormat::Csv));
            tokio::pin!(fut);
            tokio::select! {
                _ = &mut fut => panic!("export finished early"),
                () = started2.notified() => {}
            }
        }
        tokio::time::timeout(TEST_TIMEOUT, cw2).await.unwrap();
        tokio::time::timeout(TEST_TIMEOUT, async {
            while f2.db.transaction_state(&sess2, "").await.unwrap().running {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_dir_empty(&dir2);
        verify_alive(&f2, &sess2, in_tx, &format!("drop-{mode}")).await;
        let _ = std::fs::remove_dir_all(&dir2);

        // 3. Cell too large (> 16 MiB), 4. Row too large (> 64 MiB), 5. Server error, 6. Writer error
        let cfg3 = ExtConfig::new(|sql| match sql {
            "SELECT bigcell" => ExtAction::HugeCell { oid: 25, prefix: b"a".to_vec(), total_bytes: MAX_EXPORT_CELL_BYTES + 1, fill: b'x' },
            "SELECT bigrow" => ExtAction::OversizedRowFrame { total_bytes: MAX_EXPORT_ROW_FRAME_BYTES + 1 },
            "SELECT err" => ExtAction::Portal {
                cols: vec![ExtCol { name: "x".to_owned(), oid: 25 }],
                rows: vec![vec![Some(b"r1".to_vec())], vec![Some(b"r2".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
                error_at_row: Some((1, "42P01".to_owned(), "boom".to_owned())),
                wait_cancel_at_row: None,
            },
            "SELECT ok" | "SELECT ping" => ok_rows(),
            _ => ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() },
        });
        let (f3, _pg3, sess3) = setup(cfg3).await;
        let dir3 = temp_dir(&format!("multi-{mode}"));
        let cases = [
            ("bigcell", "SELECT bigcell", Code::DatabaseExportTooLarge, "16 MiB", false),
            ("bigrow", "SELECT bigrow", Code::DatabaseExportTooLarge, "64 MiB", false),
            ("err", "SELECT err", Code::DatabaseQueryFailed, "", false),
            ("writer", "SELECT ok", Code::Internal, "", true),
        ];
        for (name, sql, want_code, want_msg, fail_write) in cases {
            if in_tx {
                f3.db.run_query(run_in(&sess3, "BEGIN")).await.unwrap();
            }
            if fail_write {
                f3.db.fail_export_write.store(true, Ordering::Release);
            }
            let tok = grant(&f3, &sess3, &dir3.join(format!("{name}.csv"))).await;
            let err = tokio::time::timeout(TEST_TIMEOUT, f3.db.export_result(req(&sess3, &tok, sql, ExportFormat::Csv)))
                .await
                .unwrap()
                .unwrap_err();
            assert_eq!(err.code(), want_code, "{name}-{mode}: {err:?}");
            if !want_msg.is_empty() {
                assert!(err.message().contains(want_msg), "{name}-{mode}: unexpected message: {}", err.message());
            }
            assert_dir_empty(&dir3);
            verify_alive(&f3, &sess3, in_tx, &format!("{name}-{mode}")).await;
        }
        let _ = std::fs::remove_dir_all(&dir3);
    }
}

#[tokio::test]
async fn cancel_during_wrapper_entry_stops_before_query_and_cleans_up() {
    for in_tx in [false, true] {
        let target_stmt = if in_tx { "SET TRANSACTION READ ONLY" } else { "BEGIN READ ONLY" };
        let entry_hit = Arc::new(Notify::new());
        let entry_cb = Arc::clone(&entry_hit);
        let cfg = ExtConfig::new(move |sql| {
            if sql == target_stmt {
                entry_cb.notify_one();
            }
            if sql == "SELECT ping" {
                ok_rows()
            } else {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
            }
        });
        let (f, pg, sess) = setup(cfg).await;
        if in_tx {
            f.db.run_query(run_in(&sess, "BEGIN")).await.unwrap();
        }
        pg.obs.lock().unwrap().queries.clear();
        let dir = temp_dir(if in_tx { "entry-tx" } else { "entry-idle" });
        let tok = grant(&f, &sess, &dir.join("out.csv")).await;
        let db = Arc::clone(&f.db);
        let s = sess.clone();
        let wait_entry = entry_hit.notified();
        tokio::pin!(wait_entry);
        wait_entry.as_mut().enable();
        let task = tokio::spawn(async move { db.export_result(req(&s, &tok, "SELECT never", ExportFormat::Csv)).await });
        tokio::time::timeout(TEST_TIMEOUT, wait_entry).await.unwrap();
        let _ = tokio::time::timeout(TEST_TIMEOUT, f.db.cancel_query(&sess, "")).await.unwrap().unwrap();
        let err = tokio::time::timeout(TEST_TIMEOUT, task).await.unwrap().unwrap().unwrap_err();
        assert_eq!(err.code(), Code::Canceled);
        let qs = pg.obs.lock().unwrap().queries.clone();
        assert!(!qs.iter().any(|q| q == "SELECT never"), "user statement ran after cancel: {qs:?}");
        if in_tx {
            assert!(qs.iter().any(|q| q == "RELEASE SAVEPOINT fugue_export"), "savepoint not released: {qs:?}");
        } else {
            assert!(qs.iter().any(|q| q == "ROLLBACK"), "idle tx not rolled back: {qs:?}");
        }
        assert_dir_empty(&dir);
        verify_alive(&f, &sess, in_tx, if in_tx { "entry-tx" } else { "entry-idle" }).await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn zero_column_result_writes_valid_json() {
    let cfg = ExtConfig::new(|sql| {
        if sql == "SELECT FROM t" {
            ExtAction::Portal {
                cols: Vec::new(),
                rows: vec![vec![], vec![], vec![]],
                notices: Vec::new(),
                tag: "SELECT 3".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: None,
            }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    let (f, _pg, sess) = setup(cfg).await;
    let dir = temp_dir("zerocol");
    let path = dir.join("zero.json");
    let tok = grant(&f, &sess, &path).await;
    let out = tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(req(&sess, &tok, "SELECT FROM t", ExportFormat::Json)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out.rows, 3);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[\n{},\n{},\n{}\n]\n");
    let _ = std::fs::remove_dir_all(&dir);
}
