//! Fake PostgreSQL tests for `CountRows` (`BEGIN READ ONLY`, limit, cancel paths, errors).

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Code;
use tokio::sync::Notify;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{draft, draft_of, Fixture};
use crate::catalog::cache::{CatalogKey, StoreStamp};
use crate::catalog::model::{Column, Ident, ObjectKind, TableDescription};
use crate::time::millis;
use crate::{Auth, BrowseInput, Connection, CountInput, Draft, SaveInput, SaveMode, SslChoice, SslMode};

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

fn ident(name: &str) -> Ident {
    Ident { name: name.to_owned(), display: name.to_owned() }
}

async fn seed_items(f: &Fixture, conn: &Connection) {
    let lease = f.db.acquire(&conn.id, "").await.unwrap();
    let stamp = StoreStamp { gen: lease.gen(), rev: millis(conn.updated_at), epoch: f.db.catalog.epoch(&conn.id) };
    let desc = TableDescription {
        schema: ident("public"),
        name: ident("items"),
        kind: ObjectKind::Table,
        columns: vec![Column { name: ident("id"), col_type: "integer".to_owned(), nullable: false, ..Column::default() }],
        ..TableDescription::default()
    };
    f.db.catalog.store_table(CatalogKey::new(&conn.id, "", "public"), stamp, "items", 128, Arc::new(desc));
}

fn count_req(session_id: &str, filter: &str) -> CountInput {
    CountInput {
        session_id: session_id.to_owned(),
        workspace_id: String::new(),
        schema: "public".to_owned(),
        table: "items".to_owned(),
        filter: filter.to_owned(),
    }
}

#[tokio::test]
async fn count_uses_begin_read_only_keeps_cursor_and_writes_no_history() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql == "BEGIN READ ONLY" {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
        } else if sql.starts_with("SELECT COUNT(*)") {
            ExtAction::Rows {
                cols: vec![ExtCol { name: "count".to_owned(), oid: 20 }],
                rows: vec![vec![Some(b"42".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        } else {
            ExtAction::Portal {
                cols: vec![ExtCol { name: "id".to_owned(), oid: 23 }],
                rows: vec![vec![Some(b"1".to_vec())], vec![Some(b"2".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 2".to_owned(),
                error_at_row: None,
                wait_cancel_at_row: None,
            }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("cnt", pg.addr.port()), "").await.unwrap();
    seed_items(&f, &c).await;
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let browse =
        f.db.browse_table(BrowseInput {
            session_id: sess.session_id.clone(),
            workspace_id: String::new(),
            schema: "public".to_owned(),
            table: "items".to_owned(),
            filter: String::new(),
            sort_column_index: None,
            sort_desc: false,
            page_rows: 1,
            acknowledged_warning: false,
            fk_jump: None,
        })
        .await
        .unwrap();
    assert!(browse.result.has_more);

    let cnt = f.db.count_rows(count_req(&sess.session_id, "id > 0")).await.unwrap();
    assert!(cnt.error.is_none(), "unexpected error: {:?}", cnt.error);
    assert_eq!(cnt.rows, 42);

    let queries = pg.queries();
    let begin_idx = queries.iter().position(|q| q == "BEGIN READ ONLY").unwrap();
    let count_idx = queries.iter().position(|q| q == "SELECT COUNT(*) FROM \"public\".\"items\" WHERE (id > 0\n)").unwrap();
    assert!(begin_idx < count_idx);

    let p2 = f.db.fetch_page(&sess.session_id, "", &browse.query_id, 1).await.unwrap();
    assert_eq!(p2.rows.len(), 1);
    assert!(!p2.has_more);

    let hist = f.db.list_history(&c.id, "", "", 10).await.unwrap();
    assert_eq!(hist.len(), 1, "CountRows must not write history");
    f.db.close().await;
}

#[tokio::test]
async fn count_limits_to_four_and_ignores_cancel_query() {
    let started = Arc::new(Notify::new());
    let cancel_seen = Arc::new(Notify::new());
    let mut cfg = ExtConfig::new(|sql| {
        if sql == "BEGIN READ ONLY" {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
        } else {
            ExtAction::WaitCancel
        }
    });
    cfg.query_started = Some(Arc::clone(&started));
    cfg.cancel_seen = Some(Arc::clone(&cancel_seen));
    let pg = FakePgExt::start(cfg).await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("cnt-lim", pg.addr.port()), "").await.unwrap();
    seed_items(&f, &c).await;
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let mut tasks = Vec::new();
    for _ in 0..4 {
        let w = started.notified();
        tokio::pin!(w);
        w.as_mut().enable();
        let (db, sid) = (Arc::clone(&f.db), sess.session_id.clone());
        tasks.push(tokio::spawn(async move { db.count_rows(count_req(&sid, "")).await }));
        tokio::time::timeout(Duration::from_secs(3), w).await.unwrap();
    }

    // Wait for all 4 SELECT COUNT(*) statements to actually start on the server.
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if pg.queries().iter().filter(|q| q.starts_with("SELECT COUNT(*)")).count() == 4 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    // Bounded: without the limit the fifth count starts and waits for a cancel that never comes.
    let fifth = tokio::time::timeout(Duration::from_secs(3), f.db.count_rows(count_req(&sess.session_id, "")))
        .await
        .expect("the fifth count was not refused")
        .unwrap_err();
    assert_eq!(fifth.code(), Code::DatabaseSessionBusy);

    // CancelQuery must not stop any running count.
    assert!(!f.db.cancel_query(&sess.session_id, "").await.unwrap());
    assert!(pg.cancels().is_empty());

    // Closing the session sends CancelRequest to all 4 counts.
    f.db.close_session(&sess.session_id, "").await.unwrap();
    for t in tasks {
        let out = tokio::time::timeout(Duration::from_secs(3), t).await.unwrap().unwrap().unwrap();
        assert_eq!(out.error.unwrap().error_code, Code::Canceled);
    }
    assert_eq!(pg.cancels().len(), 4);
    f.db.close().await;
}

#[tokio::test]
async fn count_drop_vault_lock_save_and_delete_send_cancel_request() {
    for trigger in ["drop", "lock", "save", "delete"] {
        let started = Arc::new(Notify::new());
        let cancel_seen = Arc::new(Notify::new());
        let mut cfg = ExtConfig::new(|sql| {
            if sql == "BEGIN READ ONLY" {
                ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
            } else {
                ExtAction::WaitCancel
            }
        });
        cfg.query_started = Some(Arc::clone(&started));
        cfg.cancel_seen = Some(Arc::clone(&cancel_seen));
        let pg = FakePgExt::start(cfg).await;

        let f = Fixture::new().await;
        let c = f.save(pg_draft(trigger, pg.addr.port()), "").await.unwrap();
        seed_items(&f, &c).await;
        let sess = f.db.open_session(&c.id, "", "").await.unwrap();

        let cw = cancel_seen.notified();
        tokio::pin!(cw);
        cw.as_mut().enable();

        let db = Arc::clone(&f.db);
        let mut fut = Box::pin(db.count_rows(count_req(&sess.session_id, "")));
        let got = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                tokio::select! {
                    r = &mut fut => break Some(r),
                    _ = tokio::time::sleep(Duration::from_millis(5)) => {
                        if pg.queries().iter().any(|q| q.starts_with("SELECT COUNT(*)")) {
                            break None;
                        }
                    }
                }
            }
        })
        .await
        .unwrap();
        assert!(got.is_none(), "{trigger}: count finished early");

        match trigger {
            "drop" => drop(fut),
            "lock" => {
                f.vault.lock();
                let out = tokio::time::timeout(Duration::from_secs(3), fut).await.unwrap().unwrap();
                assert_eq!(out.error.unwrap().error_code, Code::Canceled);
            }
            "save" => {
                let mut edited = draft_of(&c);
                edited.settings.comment = "updated".to_owned();
                let _ = f.db.save(SaveInput { draft: edited, ..SaveInput::default() }).await.unwrap();
                let out = tokio::time::timeout(Duration::from_secs(3), fut).await.unwrap().unwrap();
                assert_eq!(out.error.unwrap().error_code, Code::Canceled);
            }
            "delete" => {
                f.db.delete(c.id.clone(), String::new()).await.unwrap();
                let out = tokio::time::timeout(Duration::from_secs(3), fut).await.unwrap().unwrap();
                assert_eq!(out.error.unwrap().error_code, Code::Canceled);
            }
            _ => unreachable!(),
        }
        tokio::time::timeout(Duration::from_secs(3), cw).await.unwrap();
        assert_eq!(pg.cancels().len(), 1, "{trigger}: expected CancelRequest");
        f.db.close().await;
    }
}

#[tokio::test]
async fn count_puts_server_error_in_response_and_refuses_untrusted_conn() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql == "BEGIN READ ONLY" {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "BEGIN".to_owned() }
        } else {
            ExtAction::Error { sqlstate: "25006".to_owned(), message: "read-only transaction".to_owned(), position: 0 }
        }
    }))
    .await;
    let f = Fixture::new().await;
    let c = f.save(pg_draft("cnt-err", pg.addr.port()), "").await.unwrap();
    seed_items(&f, &c).await;
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.count_rows(count_req(&sess.session_id, "bad()")).await.unwrap();
    let err = out.error.unwrap();
    assert_eq!(err.error_code, Code::DatabaseQueryFailed);
    assert_eq!(err.sql_state, "25006");
    f.db.close().await;

    let mut cfg = ExtConfig::new(|_| ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "OK".to_owned() });
    cfg.client_encoding = "LATIN1".to_owned();
    let pg_u = FakePgExt::start(cfg).await;
    let f2 = Fixture::new().await;
    let c2 = f2.save(pg_draft("cnt-untrusted", pg_u.addr.port()), "").await.unwrap();
    seed_items(&f2, &c2).await;
    let sess2 = f2.db.open_session(&c2.id, "", "").await.unwrap();
    let err = f2.db.count_rows(count_req(&sess2.session_id, "")).await.unwrap_err();
    assert_eq!(err.code(), Code::DatabaseInvalidFilter);
    assert!(err.message().contains("SET client_encoding = 'UTF8'"));
    f2.db.close().await;
}
