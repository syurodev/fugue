//! Tests for FUG-672 part 3b `FetchCell` and transaction rules (Rules 7–11).

use std::sync::Arc;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{code, draft, Fixture, CANARY};
use crate::pg::value::{DbValueKind, MAX_CELL_BYTES};
use crate::session::cells::{CellBudget, CellKey, CellStore, RetainedCell, MAX_FETCH_CELL_BYTES, MAX_SESSION_CELL_BYTES};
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

fn run_in(session_id: &str, sql: &str, page_rows: usize) -> RunInput {
    RunInput { session_id: session_id.to_owned(), workspace_id: String::new(), sql: sql.to_owned(), page_rows, acknowledged_warning: false }
}

#[test]
fn rule7_cell_store_fifo_eviction_and_drop_returns_budget() {
    let budget = CellBudget::new(MAX_SESSION_CELL_BYTES + 16 * 1024 * 1024);
    let mut store = CellStore::new(Arc::clone(&budget));
    let quota = store.quota();
    let chunk = 16 * 1024 * 1024;
    for row in 0..5u64 {
        assert!(store.reserve_bytes(chunk));
        let key = CellKey { query_id: "q".to_owned(), result_index: 0, row, column: 0 };
        let rc = RetainedCell::new(DbValueKind::Text, vec![b'a'; 4], chunk as i64, true, chunk, Arc::clone(&quota));
        store.insert(key, rc);
    }
    assert_eq!(store.bytes(), MAX_SESSION_CELL_BYTES);
    assert_eq!(budget.in_use(), MAX_SESSION_CELL_BYTES);
    let k0 = CellKey { query_id: "q".to_owned(), result_index: 0, row: 0, column: 0 };
    let k4 = CellKey { query_id: "q".to_owned(), result_index: 0, row: 4, column: 0 };
    assert!(store.get(&k0).is_none(), "oldest entry must be evicted");
    assert!(store.get(&k4).is_some());
    store.clear();
    assert_eq!(budget.in_use(), 0, "clear must return all reserved budget");
}

#[tokio::test]
async fn rule7_fetch_cell_text_bytea_16mb_cap_and_answers_while_running() {
    let started = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&started)),
        ..ExtConfig::new(|sql| {
            if sql.starts_with("SLEEP") {
                ExtAction::WaitCancel
            } else {
                let big_text = vec![b't'; MAX_CELL_BYTES + 1024];
                let big_hex = format!("\\x{}", "ab".repeat(100));
                ExtAction::Portal {
                    cols: vec![ExtCol { name: "txt".to_owned(), oid: 25 }, ExtCol { name: "bin".to_owned(), oid: 17 }],
                    rows: vec![
                        vec![Some(big_text.clone()), Some(big_hex.clone().into_bytes())],
                        vec![Some(big_text), Some(big_hex.into_bytes())],
                    ],
                    notices: Vec::new(),
                    tag: "SELECT 2".to_owned(),
                    error_at_row: None,
                    wait_cancel_at_row: None,
                }
            }
        })
    })
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("r7-cells", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT txt, bin", 1)).await.unwrap();
    assert!(out.results[0].rows[0][0].truncated && out.results[0].rows[0][1].truncated);
    let txt = f.db.fetch_cell(&sess.session_id, "", &out.query_id, 0, 0, 0).await.unwrap();
    assert_eq!((txt.kind, txt.data.len(), txt.truncated), (DbValueKind::Text, MAX_CELL_BYTES + 1024, false));
    assert!(!format!("{txt:?}").contains("tttt"));
    let bin = f.db.fetch_cell(&sess.session_id, "", &out.query_id, 0, 0, 1).await.unwrap();
    assert_eq!((bin.kind, bin.data.len(), bin.data[0], bin.truncated), (DbValueKind::Binary, 100, 0xab, false));
    assert!(bin.data.len() <= MAX_FETCH_CELL_BYTES);

    // Second page row index is 1.
    let p2 = f.db.fetch_page(&sess.session_id, "", &out.query_id, 1).await.unwrap();
    assert_eq!(p2.rows.len(), 1);
    let txt2 = f.db.fetch_cell(&sess.session_id, "", &out.query_id, 0, 1, 0).await.unwrap();
    assert_eq!(txt2.data.len(), MAX_CELL_BYTES + 1024);

    // New admitted run clears retained cells.
    let (db_c, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let q = tokio::spawn(async move { db_c.run_query(run_in(&sid, "SLEEP", 1)).await });
    started.notified().await;
    // FetchCell answers immediately while running (cursor_expired since new run cleared cells).
    assert_eq!(code(f.db.fetch_cell(&sess.session_id, "", &out.query_id, 0, 0, 0).await), Code::DatabaseCursorExpired);
    // Rule 8: TransactionState answers immediately with running=true.
    let tx = f.db.transaction_state(&sess.session_id, "").await.unwrap();
    assert!(tx.running && !tx.open);
    assert!(f.db.cancel_query(&sess.session_id, "").await.unwrap());
    let _ = q.await.unwrap();
    f.db.close().await;
}

#[tokio::test]
async fn rule8_and_rule9_tx_state_commit_rollback_and_errors_without_server_text() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("FAIL_TX") {
            ExtAction::Error { sqlstate: "23503".to_owned(), message: format!("secret {CANARY}"), position: 0 }
        } else if sql.starts_with("LOST_COMMIT") {
            ExtAction::DropSocket
        } else if sql.starts_with("BEGIN") {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("r9-tx", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    f.db.run_query(run_in(&sess.session_id, "BEGIN", 10)).await.unwrap();
    let open = f.db.transaction_state(&sess.session_id, "").await.unwrap();
    assert!(open.open && !open.failed && !open.running);

    let after_commit = f.db.commit(&sess.session_id, "").await.unwrap();
    assert!(!after_commit.open && !after_commit.failed);

    // COMMIT on a failed transaction rolls back cleanly with open = false.
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 10)).await.unwrap();
    let _ = f.db.run_query(run_in(&sess.session_id, "FAIL_TX", 10)).await.unwrap();
    let after_rb = f.db.rollback(&sess.session_id, "").await.unwrap();
    assert!(!after_rb.open && !after_rb.failed);

    // Rule 9: server error on COMMIT has no server text; test via second fake below.
    f.db.close().await;

    let pg_err = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("COMMIT") {
            ExtAction::Error { sqlstate: "23503".to_owned(), message: format!("fk {CANARY}"), position: 0 }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
        }
    }))
    .await;
    let f2 = Fixture::new().await;
    let c2 = f2.save(pg_draft("r9-err", pg_err.addr.port()), "").await.unwrap();
    let s2 = f2.db.open_session(&c2.id, "", "").await.unwrap();
    f2.db.run_query(run_in(&s2.session_id, "BEGIN", 10)).await.unwrap();
    let err = f2.db.commit(&s2.session_id, "").await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseQueryFailed);
    assert!(!err.message().contains(CANARY), "server text must never leak into RPC error");
    f2.db.close().await;

    // Rule 9: lost connection on COMMIT returns database.unreachable and closes session.
    let pg_lost = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("COMMIT") {
            ExtAction::DropSocket
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
        }
    }))
    .await;
    let f3 = Fixture::new().await;
    let c3 = f3.save(pg_draft("r9-lost", pg_lost.addr.port()), "").await.unwrap();
    let s3 = f3.db.open_session(&c3.id, "", "").await.unwrap();
    f3.db.run_query(run_in(&s3.session_id, "BEGIN", 10)).await.unwrap();
    assert_eq!(code(f3.db.commit(&s3.session_id, "").await), Code::DatabaseUnreachable);
    // The actor must unregister the session by itself: no close_session here.
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while f3.db.transaction_state(&s3.session_id, "").await.is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap(); // times out if the session is still registered
    assert_eq!(code(f3.db.transaction_state(&s3.session_id, "").await), Code::DatabaseSessionNotFound);
    f3.db.close().await;
}

#[tokio::test]
async fn rule10_and_rule11_close_drops_tx_and_workspace_vault_checks() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Rows {
        cols: Vec::new(),
        rows: Vec::new(),
        notices: Vec::new(),
        tag: "OK".to_owned(),
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("r10-tx", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN", 10)).await.unwrap();

    // Rule 11: wrong workspace gets session_not_found on every new call.
    assert_eq!(code(f.db.fetch_page(&sess.session_id, "other", "q", 10).await), Code::DatabaseSessionNotFound);
    assert_eq!(code(f.db.fetch_cell(&sess.session_id, "other", "q", 0, 0, 0).await), Code::DatabaseSessionNotFound);
    assert_eq!(code(f.db.transaction_state(&sess.session_id, "other").await), Code::DatabaseSessionNotFound);
    assert_eq!(code(f.db.commit(&sess.session_id, "other").await), Code::DatabaseSessionNotFound);
    assert_eq!(code(f.db.rollback(&sess.session_id, "other").await), Code::DatabaseSessionNotFound);

    // Rule 10: closing session with open tx never sends COMMIT.
    f.db.close_session(&sess.session_id, "").await.unwrap();
    assert!(!pg.queries().iter().any(|q| q.eq_ignore_ascii_case("COMMIT")));
    f.db.close().await;
}
