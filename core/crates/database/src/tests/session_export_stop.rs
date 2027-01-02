//! Tests verifying that an open cursor is closed before export and that session close, vault lock,
//! connection save, and connection delete all stop an in-flight export cleanly with no temp file.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{draft, Fixture};
use crate::{Auth, Draft, ExportFormat, ExportGrantInput, ExportInput, RunInput, SaveInput, SaveMode, SslChoice, SslMode};

const TEST_TIMEOUT: Duration = Duration::from_secs(5);
const OWNER: &str = "conn-stop";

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
    let dir = std::env::temp_dir().join(format!("fugue-export-stop-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn assert_dir_empty(dir: &Path) {
    let items: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(items.is_empty(), "leftover files in dir: {items:?}");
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

fn export_req(sess: &str, token: &str, sql: &str) -> ExportInput {
    ExportInput {
        session_id: sess.to_owned(),
        workspace_id: String::new(),
        sql: sql.to_owned(),
        format: ExportFormat::Csv,
        grant_token: token.to_owned(),
        owner: OWNER.to_owned(),
        overwrite: false,
        omit_header: false,
        schema: String::new(),
        table: String::new(),
    }
}

#[tokio::test]
async fn open_cursor_is_closed_before_export() {
    let cfg = ExtConfig::new(|sql| {
        if sql == "SELECT cur" {
            ExtAction::Portal {
                cols: vec![ExtCol { name: "id".to_owned(), oid: 23 }],
                rows: vec![vec![Some(b"1".to_vec())], vec![Some(b"2".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 2".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: None,
            }
        } else if sql == "SELECT exp" {
            ExtAction::Rows {
                cols: vec![ExtCol { name: "id".to_owned(), oid: 23 }],
                rows: vec![vec![Some(b"9".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    });
    let f = Fixture::locked(None);
    f.unlock().await;
    let pg = FakePgExt::start(cfg).await;
    let conn = f.db.save(SaveInput { draft: pg_draft("exp-cur", pg.addr.port()), ..Default::default() }).await.unwrap();
    let sess = tokio::time::timeout(TEST_TIMEOUT, f.db.open_session(&conn.id, "", "")).await.unwrap().unwrap().session_id;
    let run =
        f.db.run_query(RunInput {
            session_id: sess.clone(),
            workspace_id: String::new(),
            sql: "SELECT cur".to_owned(),
            page_rows: 1,
            acknowledged_warning: false,
        })
        .await
        .unwrap();
    assert!(run.results[0].has_more);
    assert_eq!(pg.obs.lock().unwrap().close_count, 0);

    let dir = temp_dir("cursor");
    let tok = grant(&f, &sess, &dir.join("out.csv")).await;
    let out = tokio::time::timeout(TEST_TIMEOUT, f.db.export_result(export_req(&sess, &tok, "SELECT exp"))).await.unwrap().unwrap();
    assert_eq!(out.rows, 1);
    assert!(pg.obs.lock().unwrap().close_count >= 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn close_lock_save_and_delete_stop_inflight_export() {
    for kind in ["close", "lock", "save", "delete"] {
        let slow_started = Arc::new(Notify::new());
        let cancel_seen = Arc::new(Notify::new());
        let slow_cb = Arc::clone(&slow_started);
        let mut cfg = ExtConfig::new(move |sql| {
            if sql == "SELECT slow" {
                slow_cb.notify_one();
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
        cfg.cancel_seen = Some(Arc::clone(&cancel_seen));
        let f = Fixture::locked(None);
        f.unlock().await;
        let pg = FakePgExt::start(cfg).await;
        let conn = f.db.save(SaveInput { draft: pg_draft("exp-stop", pg.addr.port()), ..Default::default() }).await.unwrap();
        let sess = tokio::time::timeout(TEST_TIMEOUT, f.db.open_session(&conn.id, "", "")).await.unwrap().unwrap().session_id;
        let dir = temp_dir(kind);
        let tok = grant(&f, &sess, &dir.join("out.csv")).await;

        let started_wait = slow_started.notified();
        tokio::pin!(started_wait);
        started_wait.as_mut().enable();
        let cancel_wait = cancel_seen.notified();
        tokio::pin!(cancel_wait);
        cancel_wait.as_mut().enable();

        let db = Arc::clone(&f.db);
        let sess_task = sess.clone();
        let task = tokio::spawn(async move { db.export_result(export_req(&sess_task, &tok, "SELECT slow")).await });
        tokio::time::timeout(TEST_TIMEOUT, started_wait).await.unwrap();

        match kind {
            "close" => tokio::time::timeout(TEST_TIMEOUT, f.db.close_session(&sess, "")).await.unwrap().unwrap(),
            "lock" => f.vault.lock(),
            "save" => {
                let mut d = pg_draft("exp-stop", pg.addr.port());
                d.id = conn.id.clone();
                d.settings.comment = "changed".to_owned();
                let _ = tokio::time::timeout(TEST_TIMEOUT, f.db.save(SaveInput { draft: d, ..Default::default() })).await.unwrap().unwrap();
            }
            "delete" => tokio::time::timeout(TEST_TIMEOUT, f.db.delete(conn.id, String::new())).await.unwrap().unwrap(),
            _ => unreachable!(),
        }
        tokio::time::timeout(TEST_TIMEOUT, cancel_wait).await.unwrap();
        let res = tokio::time::timeout(TEST_TIMEOUT, task).await.unwrap().unwrap();
        assert!(res.is_err(), "{kind}: expected export error");
        assert_dir_empty(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
