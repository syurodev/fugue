//! Protocol, value encoding, streaming cell, COPY, notice, history, and unimplemented tests
//! for PostgreSQL query sessions (FUG-672 part 3a).

use std::sync::atomic::Ordering;

use fugue_platform::errcode::Code;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{draft, Fixture, CANARY};
use crate::{is_session_unimplemented, Auth, DbValueKind, Draft, Engine, RunInput, SaveMode, SslChoice, SslMode};

fn pg_draft(name: &str, port: u16, label: &str) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.env_label = label.to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn col(name: &str, oid: u32) -> ExtCol {
    ExtCol { name: name.to_owned(), oid }
}

fn run_in(session_id: &str, workspace_id: &str, sql: &str) -> RunInput {
    RunInput {
        session_id: session_id.to_owned(),
        workspace_id: workspace_id.to_owned(),
        sql: sql.to_owned(),
        page_rows: 0,
        acknowledged_warning: false,
    }
}

#[tokio::test]
async fn extended_protocol_values_types_and_history() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("SELECT 1") {
            ExtAction::Rows {
                cols: vec![
                    col("n", 25),
                    col("b", 16),
                    col("i", 23),
                    col("bi", 20),
                    col("dec", 1700),
                    col("fl", 701),
                    col("by", 17),
                    col("dt", 1082),
                    col("tm", 1266),
                    col("ts", 1184),
                    col("js", 3802),
                    col("arr", 1007),
                    col("unk", 99999),
                ],
                rows: vec![vec![
                    None,
                    Some(b"t".to_vec()),
                    Some(b"42".to_vec()),
                    Some(b"9007199254740993".to_vec()),
                    Some(b"12.34".to_vec()),
                    Some(b"3.5".to_vec()),
                    Some(b"\\xdeadbeef".to_vec()),
                    Some(b"2026-12-31".to_vec()),
                    Some(b"12:34:56+07".to_vec()),
                    Some(b"2026-12-31 12:34:56+07".to_vec()),
                    Some(b"{\"a\":1}".to_vec()),
                    Some(b"{1,2}".to_vec()),
                    Some(b"custom".to_vec()),
                ]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        } else {
            ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "INSERT 0 3".to_owned() }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("vals", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let out = f.db.run_query(run_in(&sess.session_id, "", "SELECT 1; INSERT INTO t VALUES (1)")).await.unwrap();
    assert_eq!(out.results.len(), 2);
    assert!(!pg.obs.lock().unwrap().saw_simple_query, "simple query must never be used");
    assert_eq!(pg.obs.lock().unwrap().result_formats, vec![vec![0], vec![0]]);

    let r0 = &out.results[0];
    assert_eq!(r0.columns[8].type_name, "timetz");
    assert_eq!(r0.columns[11].type_name, "_int4");
    assert_eq!(r0.columns[12].type_name, "oid:99999");

    let row = &r0.rows[0];
    assert_eq!(row[0].kind, DbValueKind::Null);
    assert_eq!((row[1].kind, row[1].bool_value), (DbValueKind::Bool, true));
    assert_eq!((row[2].kind, row[2].int_value), (DbValueKind::Int, 42));
    assert_eq!((row[3].kind, row[3].text.as_str()), (DbValueKind::BigInt, "9007199254740993"));
    assert_eq!((row[4].kind, row[4].text.as_str()), (DbValueKind::Decimal, "12.34"));
    assert_eq!((row[5].kind, row[5].text.as_str()), (DbValueKind::Float, "3.5"));
    assert_eq!((row[6].kind, row[6].text.as_str(), row[6].length, row[6].truncated), (DbValueKind::Binary, "deadbeef", 4, false));
    assert_eq!((row[7].kind, row[7].text.as_str()), (DbValueKind::Date, "2026-12-31"));
    assert_eq!((row[8].kind, row[8].text.as_str()), (DbValueKind::Time, "12:34:56+07"));
    assert_eq!((row[9].kind, row[9].text.as_str()), (DbValueKind::Timestamp, "2026-12-31 12:34:56+07"));
    assert_eq!((row[10].kind, row[10].text.as_str()), (DbValueKind::Json, "{\"a\":1}"));
    assert_eq!((row[11].kind, row[11].text.as_str()), (DbValueKind::Other, "{1,2}"));
    assert_eq!((row[12].kind, row[12].text.as_str()), (DbValueKind::Other, "custom"));

    assert_eq!((out.results[1].has_rows_affected, out.results[1].rows_affected), (true, 3));

    let hist = f.db.list_history(&c.id, "", "", 10).await.unwrap();
    assert_eq!(hist.len(), 2);
    assert_eq!(hist.iter().filter(|h| h.source == "user").count(), 2);
    f.db.close().await;
}

#[tokio::test]
async fn mysql_and_other_database_return_unimplemented() {
    let f = Fixture::new().await;
    let mut mysql = pg_draft("my", 3306, "dev");
    mysql.engine = Some(Engine::MySql);
    let my = f.save(mysql, "").await.unwrap();
    assert!(is_session_unimplemented(&f.db.open_session(&my.id, "", "").await.unwrap_err()));

    let mut pg_d = pg_draft("pg-other", 5432, "dev");
    pg_d.settings.database = "shop".to_owned();
    let pg = f.save(pg_d, "").await.unwrap();
    assert!(is_session_unimplemented(&f.db.open_session(&pg.id, "", "otherdb").await.unwrap_err()));
    f.db.close().await;
}

#[tokio::test]
async fn rule8_copy_in_out_and_both_refused_and_next_statement_works() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("COPY_IN") {
            ExtAction::CopyIn
        } else if sql.starts_with("COPY_OUT") {
            ExtAction::CopyOut { data_bytes: 2 * 1024 * 1024 }
        } else if sql.starts_with("COPY_BOTH") {
            ExtAction::CopyBoth
        } else {
            ExtAction::Rows {
                cols: vec![col("ok", 25)],
                rows: vec![vec![Some(b"alive".to_vec())]],
                notices: Vec::new(),
                tag: "SELECT 1".to_owned(),
            }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("copy", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    for cmd in ["COPY_IN", "COPY_OUT", "COPY_BOTH"] {
        let out = f.db.run_query(run_in(&sess.session_id, "", cmd)).await.unwrap();
        let err = out.results[0].error.as_ref().unwrap();
        assert_eq!(err.error_code, Code::DatabaseQueryFailed, "cmd={cmd}");
        let next = f.db.run_query(run_in(&sess.session_id, "", "SELECT 1")).await.unwrap();
        assert!(next.results[0].error.is_none(), "next statement after {cmd} must work");
        assert_eq!(next.results[0].rows[0][0].text, "alive");
    }
    assert!(pg.obs.lock().unwrap().saw_copy_fail);
    f.db.close().await;
}

#[tokio::test]
async fn rule9_errors_names_notices_cleaned_and_debug_safe() {
    let msg = format!("bad {} \u{0007}\u{202e}detail{}", CANARY, "x".repeat(3000));
    let pg = FakePgExt::start(ExtConfig {
        md5_auth: Some(("app".to_owned(), CANARY.to_owned())),
        ..ExtConfig::new(move |sql| {
            if sql.starts_with("ERR57014") {
                ExtAction::Error { sqlstate: "57014".to_owned(), message: "canceled".to_owned(), position: 7 }
            } else if sql.starts_with("ERR") {
                ExtAction::Error { sqlstate: "42601".to_owned(), message: msg.clone(), position: 5 }
            } else {
                let notices: Vec<(String, String)> =
                    (0..25).map(|i| ("NOTICE".to_owned(), format!("n{i} {} \u{202e}{}", CANARY, "z".repeat(1500)))).collect();
                ExtAction::Rows {
                    cols: vec![col("col_canary\u{0007}\u{202e}_xyz", 25)],
                    rows: vec![vec![Some(b"secret-row-val".to_vec())]],
                    notices,
                    tag: "SELECT 1".to_owned(),
                }
            }
        })
    })
    .await;

    let f = Fixture::new().await;
    let mut d = pg_draft("scrub", pg.addr.port(), "dev");
    d.auth = Some(Auth::UserPassword);
    d.save_mode = Some(SaveMode::UntilRestart);
    let c = f.save(d, CANARY).await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let inp = run_in(&sess.session_id, "", "ERR; SELECT 1");
    assert!(!format!("{inp:?}").contains("ERR"));
    let out = f.db.run_query(inp).await.unwrap();
    assert_eq!(out.results.len(), 1, "run must stop at first statement error");
    let err = out.results[0].error.as_ref().unwrap();
    assert_eq!((err.error_code, err.sql_state.as_str(), err.position), (Code::DatabaseQueryFailed, "42601", 5));
    assert!(!err.message.contains(CANARY));
    assert!(!err.message.contains('\u{0007}') && !err.message.contains('\u{202e}'));
    assert!(err.message.len() <= 2048);
    assert!(!format!("{err:?}").contains(&err.message));

    let canceled = f.db.run_query(run_in(&sess.session_id, "", "ERR57014")).await.unwrap();
    assert_eq!(canceled.results[0].error.as_ref().unwrap().error_code, Code::Canceled);

    let ok = f.db.run_query(run_in(&sess.session_id, "", "SELECT 1")).await.unwrap();
    assert_eq!(ok.results[0].columns[0].name, "col_canary_xyz");
    assert!(!format!("{:?}", ok.results[0].columns[0]).contains("col_canary_xyz"));
    assert!(!format!("{:?}", ok.results[0].rows[0][0]).contains("secret-row-val"));
    assert_eq!(ok.results[0].notices.len(), 20);
    for n in &ok.results[0].notices {
        assert!(!n.contains(CANARY) && !n.contains('\u{202e}') && n.len() <= 1024);
    }
    f.db.close().await;
}

#[tokio::test]
async fn rule10_streaming_16mb_cell_bytea_and_1mb_other_cap() {
    let pg = FakePgExt::start(ExtConfig::new(|sql| {
        if sql.starts_with("HUGE_TEXT") {
            ExtAction::HugeCell { oid: 25, prefix: "é".as_bytes().to_vec(), total_bytes: 16 * 1024 * 1024, fill: b'a' }
        } else if sql.starts_with("HUGE_BYTEA") {
            ExtAction::HugeCell { oid: 17, prefix: b"\\x00ff".to_vec(), total_bytes: 2 + 2 * 1024 * 1024, fill: b'a' }
        } else if sql.starts_with("OVERSIZED") {
            ExtAction::OversizedNotice
        } else {
            ExtAction::ManyRows { oid: 25, count: 5, cell_len: 4, fill: b'x' }
        }
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("stream", pg.addr.port(), "dev"), "").await.unwrap();
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let t = f.db.run_query(run_in(&sess.session_id, "", "HUGE_TEXT")).await.unwrap();
    let cell = &t.results[0].rows[0][0];
    assert!(cell.truncated);
    assert_eq!(cell.length, 16 * 1024 * 1024);
    assert!(cell.text.len() <= 64 * 1024);
    assert!(cell.text.starts_with('é'));

    let b = f.db.run_query(run_in(&sess.session_id, "", "HUGE_BYTEA")).await.unwrap();
    let bcell = &b.results[0].rows[0][0];
    assert_eq!(bcell.kind, DbValueKind::Binary);
    assert!(bcell.truncated);
    assert_eq!(bcell.length, 1024 * 1024);
    assert_eq!(bcell.text.len(), 128);
    assert!(bcell.text.starts_with("00ff"));

    let mut page_req = run_in(&sess.session_id, "", "MANY");
    page_req.page_rows = 2;
    let p = f.db.run_query(page_req).await.unwrap();
    assert_eq!(p.results[0].rows.len(), 2);
    assert!(p.results[0].cut);

    let ov = f.db.run_query(run_in(&sess.session_id, "", "OVERSIZED")).await.unwrap();
    assert_eq!(ov.results[0].error.as_ref().unwrap().error_code, Code::DatabaseUnreachable);
    assert_eq!(pg.connects.load(Ordering::SeqCst), 2, "pool + 1 dedicated session");
    f.db.close().await;
}
