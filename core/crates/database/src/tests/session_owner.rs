//! FUG-313 unit tests for PostgreSQL session ownership, orphan grace, cancel-on-disconnect,
//! reclaim, live-owner protection, disconnect-during-open, and export grant cleanup.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{code, draft, Fixture};
use crate::{
    Auth, CountInput, Draft, ExportFormat, ExportGrantInput, ExportInput, RunInput, SaveMode, SslChoice, SslMode, SESSION_ORPHAN_GRACE,
};

const WAIT: Duration = Duration::from_secs(5);
const HALF_GRACE: Duration = Duration::from_secs(15);

fn pg_draft(name: &str, port: u16) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.user = "app".to_owned();
    d.settings.database = "app".to_owned();
    d.settings.env_label = "dev".to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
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

fn ok_rows(tag: &str) -> ExtAction {
    ExtAction::Rows {
        cols: vec![ExtCol { name: "v".to_owned(), oid: 23 }],
        rows: vec![vec![Some(b"1".to_vec())]],
        notices: Vec::new(),
        tag: tag.to_owned(),
    }
}

fn default_handler(sql: &str) -> ExtAction {
    if sql.eq_ignore_ascii_case("BEGIN") || sql.eq_ignore_ascii_case("BEGIN READ ONLY") {
        ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
    } else if sql.contains("SLEEP") || sql.contains("COUNT(*)") {
        ExtAction::WaitCancel
    } else {
        ok_rows("SELECT 1")
    }
}

async fn seed_items(f: &Fixture, conn: &crate::Connection) {
    use crate::catalog::cache::{CatalogKey, StoreStamp};
    use crate::catalog::model::{Column, Ident, ObjectKind, TableDescription};
    let lease = f.db.acquire(&conn.id, "").await.unwrap();
    let stamp = StoreStamp { gen: lease.gen(), rev: crate::time::millis(conn.updated_at), epoch: f.db.catalog.epoch(&conn.id) };
    let ident = |name: &str| Ident { name: name.to_owned(), display: name.to_owned() };
    let desc = TableDescription {
        schema: ident("public"),
        name: ident("items"),
        kind: ObjectKind::Table,
        columns: vec![Column { name: ident("id"), col_type: "integer".to_owned(), nullable: false, ..Column::default() }],
        ..TableDescription::default()
    };
    f.db.catalog.store_table(CatalogKey::new(&conn.id, "", "public"), stamp, "items", 128, Arc::new(desc));
}

#[tokio::test]
async fn disconnect_then_grace_ends_terminates_session_and_drops_grants() {
    let terminate_seen = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig { terminate_seen: Some(Arc::clone(&terminate_seen)), ..ExtConfig::new(default_handler) }).await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-expire", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "conn-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN")).await.unwrap();
    assert!(f.db.transaction_state(&sess.session_id, "").await.unwrap().open);

    let export_path = f.dir.join("out.csv");
    let grant =
        f.db.register_export_grant(ExportGrantInput {
            session_id: sess.session_id.clone(),
            workspace_id: String::new(),
            owner: "conn-1".to_owned(),
            path: export_path.to_string_lossy().into_owned(),
            overwrite_allowed: true,
        })
        .await
        .unwrap();
    assert_eq!(f.db.grants.live_count(), 1);

    let term = terminate_seen.notified();
    tokio::pin!(term);
    term.as_mut().enable();

    f.db.connection_closed("conn-1");
    assert_eq!(f.db.grants.live_count(), 0, "export grants of closed owner must be dropped immediately");
    assert_eq!(f.db.sessions.live_count(), 1, "session must stay alive during grace period");

    // Advance past orphan grace deadline.
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    tokio::time::timeout(WAIT, term).await.unwrap();
    assert!(pg.obs.lock().unwrap().saw_terminate, "server must observe Terminate");
    assert_eq!(f.db.sessions.live_count(), 0);
    assert_eq!(code(f.db.transaction_state(&sess.session_id, "").await), Code::DatabaseSessionNotFound);

    // Grant token from the closed owner is gone even if a new session existed.
    let err = f.db.grants.take_matching(&grant.token, "conn-1", &sess.session_id, "", f.clock_now()).err().map(|e| e.code()).unwrap();
    assert_eq!(err, Code::DatabaseExportGrantInvalid);
    f.db.close().await;
}

#[tokio::test]
async fn reclaim_inside_grace_preserves_transaction_and_cancels_countdown() {
    let pg = FakePgExt::start(ExtConfig::new(default_handler)).await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-reclaim", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "conn-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN")).await.unwrap();

    f.db.connection_closed("conn-1");
    f.clock.advance(HALF_GRACE);

    f.db.reclaim_session(&sess.session_id, "", "conn-2").await;
    let tx = f.db.transaction_state(&sess.session_id, "").await.unwrap();
    assert!(tx.open, "transaction must stay open after reclaim");

    // Advance well past original 30s grace (but below 30m idle timeout).
    f.clock.advance(SESSION_ORPHAN_GRACE * 2);
    let out = f.db.run_query(run_in(&sess.session_id, "SELECT 1")).await.unwrap();
    assert!(out.results[0].error.is_none());
    assert!(f.db.transaction_state(&sess.session_id, "").await.unwrap().open);
    assert!(!pg.obs.lock().unwrap().saw_terminate);

    // Closing the old owner again must not orphan the reclaimed session.
    f.db.connection_closed("conn-1");
    f.clock.advance(SESSION_ORPHAN_GRACE * 2);
    assert!(f.db.transaction_state(&sess.session_id, "").await.unwrap().open);

    // Closing the new owner does orphan and expire it.
    f.db.connection_closed("conn-2");
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    assert_eq!(code(f.db.transaction_state(&sess.session_id, "").await), Code::DatabaseSessionNotFound);
    f.db.close().await;
}

#[tokio::test]
async fn running_statement_is_canceled_at_disconnect_and_session_remains_reclaimable() {
    let query_started = Arc::new(Notify::new());
    let cancel_seen = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&query_started)),
        cancel_seen: Some(Arc::clone(&cancel_seen)),
        ..ExtConfig::new(default_handler)
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-cancel-run", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "conn-1").await.unwrap();
    f.db.run_query(run_in(&sess.session_id, "BEGIN")).await.unwrap();

    let qs = query_started.notified();
    let cs = cancel_seen.notified();
    tokio::pin!(qs);
    tokio::pin!(cs);
    qs.as_mut().enable();
    cs.as_mut().enable();

    let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let running = tokio::spawn(async move { db.run_query(run_in(&sid, "SELECT SLEEP")).await });
    tokio::time::timeout(WAIT, qs).await.unwrap();

    f.db.connection_closed("conn-1");
    tokio::time::timeout(WAIT, cs).await.unwrap();
    let out = tokio::time::timeout(WAIT, running).await.unwrap().unwrap().unwrap();
    assert_eq!(out.results[0].error.as_ref().unwrap().error_code, Code::Canceled);

    // Reclaim inside grace and verify the session and its open transaction still work.
    f.db.reclaim_session(&sess.session_id, "", "conn-2").await;
    assert!(f.db.transaction_state(&sess.session_id, "").await.unwrap().open);
    let after = f.db.run_query(run_in(&sess.session_id, "SELECT 2")).await.unwrap();
    assert!(after.results[0].error.is_none());
    assert!(!pg.obs.lock().unwrap().saw_terminate);
    f.db.close().await;
}

#[tokio::test]
async fn running_export_is_canceled_at_disconnect_and_session_remains_reclaimable() {
    let query_started = Arc::new(Notify::new());
    let cancel_seen = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&query_started)),
        cancel_seen: Some(Arc::clone(&cancel_seen)),
        ..ExtConfig::new(default_handler)
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-cancel-export", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "conn-1").await.unwrap();
    let export_path = f.dir.join("export.csv");
    let grant =
        f.db.register_export_grant(ExportGrantInput {
            session_id: sess.session_id.clone(),
            workspace_id: String::new(),
            owner: "conn-1".to_owned(),
            path: export_path.to_string_lossy().into_owned(),
            overwrite_allowed: true,
        })
        .await
        .unwrap();

    let qs = query_started.notified();
    let cs = cancel_seen.notified();
    tokio::pin!(qs);
    tokio::pin!(cs);
    qs.as_mut().enable();
    cs.as_mut().enable();

    let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let exporting = tokio::spawn(async move {
        db.export_result(ExportInput {
            session_id: sid,
            workspace_id: String::new(),
            sql: "SELECT SLEEP".to_owned(),
            format: ExportFormat::Csv,
            grant_token: grant.token,
            owner: "conn-1".to_owned(),
            overwrite: true,
            omit_header: false,
            schema: String::new(),
            table: String::new(),
        })
        .await
    });
    tokio::time::timeout(WAIT, qs).await.unwrap();

    f.db.connection_closed("conn-1");
    tokio::time::timeout(WAIT, cs).await.unwrap();
    let res = tokio::time::timeout(WAIT, exporting).await.unwrap().unwrap();
    assert_eq!(code(res), Code::Canceled);

    f.db.reclaim_session(&sess.session_id, "", "conn-2").await;
    let after = f.db.run_query(run_in(&sess.session_id, "SELECT 1")).await.unwrap();
    assert!(after.results[0].error.is_none());
    f.db.close().await;
}

#[tokio::test]
async fn live_owner_cannot_be_stolen_by_second_connection() {
    let pg = FakePgExt::start(ExtConfig::new(default_handler)).await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-no-steal", pg.addr.port()), "").await.unwrap();
    let sess = f.db.open_session_owned(&conn.id, "", "", "conn-1").await.unwrap();

    f.db.reclaim_session(&sess.session_id, "", "conn-2").await;
    f.db.connection_closed("conn-2");
    f.clock.advance(SESSION_ORPHAN_GRACE * 2);

    let out = f.db.run_query(run_in(&sess.session_id, "SELECT 1")).await.unwrap();
    assert!(out.results[0].error.is_none());
    assert!(!pg.obs.lock().unwrap().saw_terminate);
    f.db.close().await;
}

#[tokio::test]
async fn disconnect_during_open_session_leaves_no_surviving_session() {
    let startup_seen = Arc::new(Notify::new());
    let release_startup = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        hang_after_n_conns: Some(0),
        startup_seen: Some(Arc::clone(&startup_seen)),
        release_startup: Some(Arc::clone(&release_startup)),
        ..ExtConfig::new(default_handler)
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-open-abort", pg.addr.port()), "").await.unwrap();

    let seen = startup_seen.notified();
    tokio::pin!(seen);
    seen.as_mut().enable();

    let (db, cid) = (Arc::clone(&f.db), conn.id.clone());
    let opening = tokio::spawn(async move { db.open_session_owned(&cid, "", "", "conn-1").await });
    tokio::time::timeout(WAIT, seen).await.unwrap();

    f.db.connection_closed("conn-1");
    release_startup.notify_waiters();

    let res = tokio::time::timeout(WAIT, opening).await.unwrap().unwrap();
    assert!(res.is_err(), "open_session_owned must fail when owner disconnects mid-open");
    f.clock.advance(SESSION_ORPHAN_GRACE + Duration::from_secs(1));
    assert_eq!(f.db.sessions.live_count(), 0);
    f.db.close().await;
}

#[tokio::test]
async fn count_rows_is_canceled_at_disconnect_and_works_after_reclaim() {
    let query_started = Arc::new(Notify::new());
    let cancel_seen = Arc::new(Notify::new());
    let pg = FakePgExt::start(ExtConfig {
        query_started: Some(Arc::clone(&query_started)),
        cancel_seen: Some(Arc::clone(&cancel_seen)),
        ..ExtConfig::new(default_handler)
    })
    .await;
    let f = Fixture::new().await;
    let conn = f.save(pg_draft("owner-cancel-count", pg.addr.port()), "").await.unwrap();
    seed_items(&f, &conn).await;
    let sess = f.db.open_session_owned(&conn.id, "", "", "conn-1").await.unwrap();

    let qs = query_started.notified();
    let cs = cancel_seen.notified();
    tokio::pin!(qs);
    tokio::pin!(cs);
    qs.as_mut().enable();
    cs.as_mut().enable();

    let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
    let counting = tokio::spawn(async move {
        db.count_rows(CountInput {
            session_id: sid,
            workspace_id: String::new(),
            schema: "public".to_owned(),
            table: "items".to_owned(),
            filter: String::new(),
        })
        .await
    });
    tokio::time::timeout(WAIT, qs).await.unwrap();

    f.db.connection_closed("conn-1");
    tokio::time::timeout(WAIT, cs).await.unwrap();
    let out = tokio::time::timeout(WAIT, counting).await.unwrap().unwrap().unwrap();
    assert_eq!(out.error.as_ref().unwrap().error_code, Code::Canceled);

    f.db.reclaim_session(&sess.session_id, "", "conn-2").await;
    // A second count runs on the reclaimed session with a fresh owner_cancel token.
    let qs2 = query_started.notified();
    let cs2 = cancel_seen.notified();
    tokio::pin!(qs2);
    tokio::pin!(cs2);
    qs2.as_mut().enable();
    cs2.as_mut().enable();
    let (db2, sid2) = (Arc::clone(&f.db), sess.session_id.clone());
    let counting2 = tokio::spawn(async move {
        db2.count_rows(CountInput {
            session_id: sid2,
            workspace_id: String::new(),
            schema: "public".to_owned(),
            table: "items".to_owned(),
            filter: String::new(),
        })
        .await
    });
    tokio::time::timeout(WAIT, qs2).await.unwrap();
    f.db.connection_closed("conn-2");
    tokio::time::timeout(WAIT, cs2).await.unwrap();
    let out2 = tokio::time::timeout(WAIT, counting2).await.unwrap().unwrap().unwrap();
    assert_eq!(out2.error.as_ref().unwrap().error_code, Code::Canceled);
    f.db.close().await;
}
