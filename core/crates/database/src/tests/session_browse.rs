//! Fake PostgreSQL tests for `BrowseTable` (filters, trust, cursor, history, quoting, FK jump).

use std::sync::Arc;

use fugue_platform::errcode::Code;

use super::fake_pg_ext::{ExtAction, ExtCol, ExtConfig, FakePgExt};
use super::{draft, Fixture};
use crate::catalog::cache::{CatalogKey, StoreStamp};
use crate::catalog::model::{Column, FkDirection, ForeignKey, Ident, ObjectKind, TableDescription};
use crate::time::millis;
use crate::{Auth, BrowseInput, Connection, DbValue, DbValueKind, Draft, FkJump, SaveMode, SslChoice, SslMode, MAX_FILTER_BYTES};

fn pg_draft(name: &str, port: u16, label: &str) -> Draft {
    let mut d = draft(name);
    d.settings.host = "127.0.0.1".to_owned();
    d.port = u32::from(port);
    d.settings.database = "shop".to_owned();
    d.settings.env_label = label.to_owned();
    d.ssl_mode = SslChoice::Mode(SslMode::Disable);
    d.auth = Some(Auth::None);
    d.save_mode = Some(SaveMode::Never);
    d
}

fn ident(name: &str) -> Ident {
    Ident { name: name.to_owned(), display: name.to_owned() }
}

fn col(name: &str, col_type: &str) -> Column {
    Column { name: ident(name), col_type: col_type.to_owned(), nullable: false, ..Column::default() }
}

fn db_val(kind: DbValueKind, text: &str, int_value: i64, bool_value: bool, length: i64, truncated: bool) -> DbValue {
    DbValue { kind, bool_value, int_value, text: text.to_owned(), length, truncated }
}

async fn seed_table(f: &Fixture, conn: &Connection, schema: &str, desc: TableDescription) {
    let lease = f.db.acquire(&conn.id, "").await.unwrap();
    let stamp = StoreStamp { gen: lease.gen(), rev: millis(conn.updated_at), epoch: f.db.catalog.epoch(&conn.id) };
    let table_name = desc.name.name.clone();
    f.db.catalog.store_table(CatalogKey::new(&conn.id, "", schema), stamp, &table_name, 128, Arc::new(desc));
}

fn users_desc(schema: &str, table: &str) -> TableDescription {
    TableDescription {
        schema: ident(schema),
        name: ident(table),
        kind: ObjectKind::Table,
        columns: vec![col("id", "integer"), col("na\"me", "text"), col("tok", "bytea"), col("active", "boolean")],
        ..TableDescription::default()
    }
}

fn orders_desc(ref_schema: &str, ref_table: &str) -> TableDescription {
    TableDescription {
        schema: ident("public"),
        name: ident("orders"),
        kind: ObjectKind::Table,
        columns: vec![col("oid", "integer"), col("uid", "integer"), col("uname", "text"), col("utok", "bytea"), col("uactive", "boolean")],
        foreign_keys: vec![ForeignKey {
            name: "fk_orders_user".to_owned(),
            direction: FkDirection::Outgoing,
            schema: ident("public"),
            table: ident("orders"),
            columns: vec![ident("uid"), ident("uname"), ident("utok"), ident("uactive")],
            ref_schema: ident(ref_schema),
            ref_table: ident(ref_table),
            ref_columns: vec![ident("id"), ident("na\"me"), ident("tok"), ident("active")],
            on_update: "no_action".to_owned(),
            on_delete: "no_action".to_owned(),
        }],
        ..TableDescription::default()
    }
}

fn ext_col(name: &str, oid: u32) -> ExtCol {
    ExtCol { name: name.to_owned(), oid }
}

fn browse_req(session_id: &str, schema: &str, table: &str, filter: &str) -> BrowseInput {
    BrowseInput {
        session_id: session_id.to_owned(),
        workspace_id: String::new(),
        schema: schema.to_owned(),
        table: table.to_owned(),
        filter: filter.to_owned(),
        sort_column_index: None,
        sort_desc: false,
        page_rows: 1,
        acknowledged_warning: false,
        fk_jump: None,
    }
}

#[tokio::test]
async fn browse_accepts_valid_filters_refuses_invalid_and_pages_cursor() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Portal {
        cols: vec![ext_col("id", 23), ext_col("name", 25)],
        rows: vec![vec![Some(b"1".to_vec()), Some(b"a".to_vec())], vec![Some(b"2".to_vec()), Some(b"b".to_vec())]],
        notices: Vec::new(),
        tag: "SELECT 2".to_owned(),
        error_at_row: None,
        wait_cancel_at_row: None,
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("browse", pg.addr.port(), "dev"), "").await.unwrap();
    seed_table(&f, &c, "my\"s", users_desc("my\"s", "u\"ser")).await;
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    for filter in ["a > 1", "name = 'x;y'", "a = 1 -- note", "id IN (SELECT id FROM t)", "   "] {
        let out = f.db.browse_table(browse_req(&sess.session_id, "my\"s", "u\"ser", filter)).await.unwrap();
        assert_eq!(out.applied_filter, filter.trim(), "filter={filter:?}");
        assert!(!out.no_backslash_escapes);
        assert!(out.result.has_more);
        assert_eq!(out.result.rows.len(), 1);
    }

    // FetchPage continues the browse cursor.
    let mut sorted = browse_req(&sess.session_id, "my\"s", "u\"ser", "a = 1 -- note");
    sorted.sort_column_index = Some(1);
    sorted.sort_desc = true;
    let out = f.db.browse_table(sorted).await.unwrap();
    let page2 = f.db.fetch_page(&sess.session_id, "", &out.query_id, 1).await.unwrap();
    assert_eq!(page2.rows.len(), 1);
    assert!(!page2.has_more);

    let last_sql = pg.queries().last().unwrap().clone();
    assert_eq!(last_sql, "SELECT * FROM \"my\"\"s\".\"u\"\"ser\" WHERE (a = 1 -- note\n) ORDER BY \"na\"\"me\" DESC LIMIT 50001");

    // Refused filters and bounds.
    for bad in ["1=1; DROP TABLE t", "true; SELECT 1", "a = 1;"] {
        let err = f.db.browse_table(browse_req(&sess.session_id, "my\"s", "u\"ser", bad)).await.unwrap_err();
        assert_eq!(err.code(), Code::DatabaseInvalidFilter, "bad={bad:?}");
    }
    let big = "a".repeat(MAX_FILTER_BYTES + 1);
    assert_eq!(
        f.db.browse_table(browse_req(&sess.session_id, "my\"s", "u\"ser", &big)).await.unwrap_err().code(),
        Code::DatabaseSQLTooLarge
    );

    let mut bad_sort = browse_req(&sess.session_id, "my\"s", "u\"ser", "");
    bad_sort.sort_column_index = Some(99);
    assert_eq!(f.db.browse_table(bad_sort).await.unwrap_err().code(), Code::InvalidArgument);

    let hist = f.db.list_history(&c.id, "", "", 20).await.unwrap();
    assert_eq!(hist.len(), 6);
    assert!(hist.iter().any(|h| h.sql.contains("ORDER BY \"na\"\"me\" DESC LIMIT 50001")));
    assert!(hist.iter().any(|h| h.sql.contains("WHERE (a > 1\n) LIMIT 50001")));
    f.db.close().await;
}

#[tokio::test]
async fn browse_refuses_untrusted_session() {
    for (enc, scs) in [("LATIN1", "on"), ("UTF8", "off")] {
        let mut cfg =
            ExtConfig::new(|_| ExtAction::Rows { cols: Vec::new(), rows: Vec::new(), notices: Vec::new(), tag: "SELECT 0".to_owned() });
        cfg.client_encoding = enc.to_owned();
        cfg.standard_conforming_strings = scs.to_owned();
        let pg = FakePgExt::start(cfg).await;

        let f = Fixture::new().await;
        let c = f.save(pg_draft("untrusted", pg.addr.port(), "dev"), "").await.unwrap();
        seed_table(&f, &c, "public", users_desc("public", "users")).await;
        let sess = f.db.open_session(&c.id, "", "").await.unwrap();

        let err = f.db.browse_table(browse_req(&sess.session_id, "public", "users", "id = 1")).await.unwrap_err();
        assert_eq!(err.code(), Code::DatabaseInvalidFilter);
        assert!(err.message().contains("SET client_encoding = 'UTF8'"), "msg={}", err.message());
        assert!(pg.queries().is_empty(), "untrusted session must not send SELECT");
        f.db.close().await;
    }
}

#[tokio::test]
async fn browse_fk_jump_binds_text_params_and_refuses_bad_values() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Portal {
        cols: vec![ext_col("id", 23)],
        rows: vec![vec![Some(b"42".to_vec())]],
        notices: Vec::new(),
        tag: "SELECT 1".to_owned(),
        error_at_row: None,
        wait_cancel_at_row: None,
    }))
    .await;

    let f = Fixture::new().await;
    let c = f.save(pg_draft("fk", pg.addr.port(), "dev"), "").await.unwrap();
    seed_table(&f, &c, "public", users_desc("public", "users")).await;
    seed_table(&f, &c, "public", orders_desc("public", "users")).await;
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();

    let good_vals = vec![
        db_val(DbValueKind::Int, "", 42, false, 0, false),
        db_val(DbValueKind::Text, "O'Brien", 0, false, 7, false),
        db_val(DbValueKind::Binary, "deadbeef", 0, false, 4, false),
        db_val(DbValueKind::Bool, "", 0, true, 0, false),
    ];
    let mut input = browse_req(&sess.session_id, "public", "users", "ignored");
    input.fk_jump = Some(FkJump {
        source_schema: "public".to_owned(),
        source_table: "orders".to_owned(),
        foreign_key: "fk_orders_user".to_owned(),
        values: good_vals.clone(),
    });
    let out = f.db.browse_table(input).await.unwrap();
    let expected_filter = "\"id\" = '42' AND \"na\"\"me\" = 'O''Brien' AND \"tok\" = '\\xdeadbeef' AND \"active\" = 'true'";
    assert_eq!(out.applied_filter, expected_filter);

    {
        let obs = pg.obs.lock().unwrap();
        assert_eq!(
            obs.queries[0],
            "SELECT * FROM \"public\".\"users\" WHERE (\"id\" = $1 AND \"na\"\"me\" = $2 AND \"tok\" = $3 AND \"active\" = $4\n) LIMIT 50001"
        );
        assert_eq!(obs.bind_param_formats[0], vec![0, 0, 0, 0]);
        assert_eq!(
            obs.bind_params[0],
            vec![Some(b"42".to_vec()), Some(b"O'Brien".to_vec()), Some(b"\\xdeadbeef".to_vec()), Some(b"true".to_vec())]
        );
    }

    let hist = f.db.list_history(&c.id, "", "", 5).await.unwrap();
    assert_eq!(hist.len(), 1);
    assert!(hist[0].sql.contains(expected_filter));

    // Refusals: NULL, truncated, binary > 64, NUL byte, bad hex, wrong count, wrong target, missing FK.
    let bad_cases = vec![
        vec![db_val(DbValueKind::Null, "", 0, false, 0, false), good_vals[1].clone(), good_vals[2].clone(), good_vals[3].clone()],
        vec![good_vals[0].clone(), db_val(DbValueKind::Text, "cut", 0, false, 100, true), good_vals[2].clone(), good_vals[3].clone()],
        vec![good_vals[0].clone(), good_vals[1].clone(), db_val(DbValueKind::Binary, "aa", 0, false, 65, false), good_vals[3].clone()],
        vec![good_vals[0].clone(), db_val(DbValueKind::Text, "a\0b", 0, false, 3, false), good_vals[2].clone(), good_vals[3].clone()],
        vec![good_vals[0].clone(), good_vals[1].clone(), db_val(DbValueKind::Binary, "zz", 0, false, 1, false), good_vals[3].clone()],
        vec![good_vals[0].clone(), good_vals[1].clone(), db_val(DbValueKind::Binary, "abc", 0, false, 2, false), good_vals[3].clone()],
        vec![good_vals[0].clone()],
    ];
    for values in bad_cases {
        let mut req = browse_req(&sess.session_id, "public", "users", "");
        req.fk_jump = Some(FkJump {
            source_schema: "public".to_owned(),
            source_table: "orders".to_owned(),
            foreign_key: "fk_orders_user".to_owned(),
            values,
        });
        assert_eq!(f.db.browse_table(req).await.unwrap_err().code(), Code::InvalidArgument);
    }

    seed_table(&f, &c, "public", users_desc("public", "other")).await;
    let mut wrong_target = browse_req(&sess.session_id, "public", "other", "");
    wrong_target.fk_jump = Some(FkJump {
        source_schema: "public".to_owned(),
        source_table: "orders".to_owned(),
        foreign_key: "fk_orders_user".to_owned(),
        values: good_vals.clone(),
    });
    assert_eq!(f.db.browse_table(wrong_target).await.unwrap_err().code(), Code::InvalidArgument);

    let mut missing_fk = browse_req(&sess.session_id, "public", "users", "");
    missing_fk.fk_jump = Some(FkJump {
        source_schema: "public".to_owned(),
        source_table: "orders".to_owned(),
        foreign_key: "no_such_fk".to_owned(),
        values: good_vals,
    });
    assert_eq!(f.db.browse_table(missing_fk).await.unwrap_err().code(), Code::InvalidArgument);
    f.db.close().await;
}

#[tokio::test]
async fn browse_enforces_schema_filter() {
    let pg = FakePgExt::start(ExtConfig::new(|_| ExtAction::Rows {
        cols: Vec::new(),
        rows: Vec::new(),
        notices: Vec::new(),
        tag: "OK".to_owned(),
    }))
    .await;
    let f = Fixture::new().await;
    let mut d = pg_draft("filtered", pg.addr.port(), "dev");
    d.settings.schema_filter = vec!["allowed".to_owned()];
    let c = f.save(d, "").await.unwrap();
    seed_table(&f, &c, "hidden", users_desc("hidden", "users")).await;
    let sess = f.db.open_session(&c.id, "", "").await.unwrap();
    let err = f.db.browse_table(browse_req(&sess.session_id, "hidden", "users", "")).await.unwrap_err();
    assert_eq!(err.code(), Code::NotFound);
    f.db.close().await;
}
