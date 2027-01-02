//! Model tests for table workbench sessions, paging, filter, warning confirmation, sort, count,
//! FK jump, failure handling, stale tickets, and vault lock (FUG-531).

use fugue_hostlink::{
    DatabaseCommand, DatabaseUpdate, DbBrowseResponse, DbColumn, DbConnection, DbCountResult, DbEngine, DbFkJump, DbIdent, DbObjectKind,
    DbResult, DbResultColumn, DbRow, DbStatementError, DbTableDescription, DbValue, DbValueKind, RpcFailure,
};

use crate::database_model::DatabaseState;
use crate::database_table::{DbCountState, DbSort, DbTableKey, DbTableStatus, TABLE_ROW_CAP};

fn conn(id: &str, engine: DbEngine, database: &str) -> DbConnection {
    DbConnection { id: id.to_owned(), name: id.to_owned(), engine, database: database.to_owned(), ..DbConnection::draft() }
}

fn table_key(conn_id: &str, database: &str, schema: &str, object: &str) -> DbTableKey {
    DbTableKey {
        owner: 1,
        workspace_id: "ws-1".to_owned(),
        connection_id: conn_id.to_owned(),
        database: database.to_owned(),
        schema: schema.to_owned(),
        object: object.to_owned(),
    }
}

fn err(code: &str) -> RpcFailure {
    RpcFailure { code: code.to_owned() }
}

fn sample_desc(estimated_rows: i64) -> DbTableDescription {
    DbTableDescription {
        schema: DbIdent::of("public".to_owned()),
        name: DbIdent::of("orders".to_owned()),
        kind: DbObjectKind::Table,
        columns: vec![
            DbColumn { name: DbIdent::of("id".to_owned()), col_type: "bigint".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("total".to_owned()), col_type: "numeric".to_owned(), ..Default::default() },
        ],
        estimated_rows,
        ..Default::default()
    }
}

fn sample_row(id: i64) -> DbRow {
    DbRow { cells: vec![DbValue { kind: DbValueKind::Int, int_value: id, ..Default::default() }] }
}

fn sample_browse(query_id: &str, rows: Vec<DbRow>, has_more: bool, applied_filter: &str) -> DbBrowseResponse {
    DbBrowseResponse {
        query_id: query_id.to_owned(),
        applied_filter: applied_filter.to_owned(),
        result: DbResult {
            columns: vec![DbResultColumn { name: "id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() }],
            rows,
            has_more,
            ..Default::default()
        },
        no_backslash_escapes: false,
    }
}

fn seed_list(state: &mut DatabaseState, workspace_id: &str, connections: Vec<DbConnection>) {
    state.read_list(workspace_id);
    let ticket = match state.commands.pop() {
        Some(DatabaseCommand::List { ticket, .. }) => ticket,
        _ => panic!("expected List"),
    };
    state.apply(DatabaseUpdate::Listed { ticket, result: Ok(fugue_hostlink::DbListing { connections, details_withheld: false }) });
}

fn open_ready(state: &mut DatabaseState, key: &DbTableKey, saved_db: &str) -> String {
    seed_list(state, "ws-1", vec![conn(&key.connection_id, DbEngine::Postgres, saved_db)]);
    state.open_table(key.clone(), None);
    let (ticket, db) = match state.commands.pop() {
        Some(DatabaseCommand::OpenSession { ticket, database, .. }) => (ticket, database),
        _ => panic!("expected OpenSession"),
    };
    state.apply(DatabaseUpdate::SessionOpened { ticket, result: Ok("sess-1".to_owned()) });
    let cmds = std::mem::take(&mut state.commands);
    assert_eq!(cmds.len(), 2);
    for cmd in cmds {
        match cmd {
            DatabaseCommand::DescribeTable { ticket, .. } => {
                state.apply(DatabaseUpdate::TableDescribed { ticket, result: Ok(Box::new(sample_desc(42))) });
            }
            DatabaseCommand::BrowseTable { ticket, .. } => {
                state.apply(DatabaseUpdate::TableBrowsed {
                    ticket,
                    result: Ok(Box::new(sample_browse("q-1", vec![sample_row(1)], true, ""))),
                });
            }
            _ => panic!("unexpected command"),
        }
    }
    db
}

#[test]
fn open_session_sends_empty_database_for_pinned_and_refuses_no_database() {
    let mut state = DatabaseState::default();
    let k_pinned = table_key("c1", "analytics", "public", "orders");
    assert_eq!(open_ready(&mut state, &k_pinned, "shop"), "");

    let k_unpinned = table_key("c2", "analytics", "public", "orders");
    seed_list(&mut state, "ws-1", vec![conn("c2", DbEngine::Postgres, "")]);
    state.open_table(k_unpinned.clone(), None);
    assert!(state.commands.is_empty());
    assert!(matches!(
        &state.table_session(&k_unpinned).unwrap().status,
        DbTableStatus::Failed(f) if f.message == "Set a database on this connection to open its tables."
    ));
}

#[test]
fn mysql_and_session_limit_and_password_required_show_plain_messages() {
    let mut state = DatabaseState::default();
    seed_list(&mut state, "ws-1", vec![conn("my", DbEngine::MySql, "shop"), conn("pg", DbEngine::Postgres, "shop")]);

    let km = table_key("my", "shop", "shop", "orders");
    state.open_table(km.clone(), None);
    assert!(state.commands.is_empty());
    assert!(matches!(&state.table_session(&km).unwrap().status, DbTableStatus::Failed(f) if f.message == "MySQL is not supported yet."));

    let kp = table_key("pg", "shop", "public", "orders");
    state.open_table(kp.clone(), None);
    let DatabaseCommand::OpenSession { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
    state.apply(DatabaseUpdate::SessionOpened { ticket, result: Err(err("database.session_limit")) });
    assert!(matches!(
        &state.table_session(&kp).unwrap().status,
        DbTableStatus::Failed(f) if f.message.contains("Too many database sessions")
    ));

    state.reload_table(&kp);
    let DatabaseCommand::OpenSession { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
    state.apply(DatabaseUpdate::SessionOpened { ticket, result: Err(err("database.password_required")) });
    assert!(state.table_session(&kp).unwrap().needs_password);
}

#[test]
fn paging_stops_at_50000_rows_and_cursor_expired_offers_reload() {
    let mut state = DatabaseState::default();
    let key = table_key("c1", "shop", "public", "orders");
    open_ready(&mut state, &key, "shop");
    let big: Vec<DbRow> = (0..TABLE_ROW_CAP).map(|i| sample_row(i as i64)).collect();
    state.browse_table(&key, String::new());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse("q-2", big, true, ""))) });

    let tab = state.table_session(&key).unwrap();
    assert_eq!(tab.rows.len(), TABLE_ROW_CAP);
    assert!(tab.at_row_cap);
    assert!(!tab.has_more);
    state.fetch_next_page(&key);
    assert!(state.commands.is_empty());

    // Exact 50,000 rows without has_more does NOT set at_row_cap.
    let exact: Vec<DbRow> = (0..TABLE_ROW_CAP).map(|i| sample_row(i as i64)).collect();
    state.browse_table(&key, String::new());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse("q-3", exact, false, ""))) });
    assert!(!state.table_session(&key).unwrap().at_row_cap);

    // Cursor expired during FetchPage.
    state.browse_table(&key, String::new());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse("q-4", vec![sample_row(1)], true, ""))) });
    state.fetch_next_page(&key);
    let DatabaseCommand::FetchPage { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected FetchPage") };
    state.apply(DatabaseUpdate::PageFetched { ticket, result: Err(err("database.cursor_expired")) });
    assert!(state.table_session(&key).unwrap().cursor_expired);
    assert!(!state.table_session(&key).unwrap().has_more);
}

#[test]
fn filter_warning_sort_and_statement_error() {
    let mut state = DatabaseState::default();
    let key = table_key("c1", "shop", "public", "orders");
    open_ready(&mut state, &key, "shop");

    state.browse_table(&key, "bad; SELECT 1".to_owned());
    let DatabaseCommand::BrowseTable { ticket, request, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    assert_eq!(request.filter, "bad; SELECT 1");
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Err(err("database.invalid_filter")) });
    assert!(matches!(&state.table_session(&key).unwrap().status, DbTableStatus::Failed(f) if f.code == "database.invalid_filter"));

    // warning_required -> one-click confirm -> resends with acknowledged_warning = true.
    state.browse_table(&key, "fn_write()".to_owned());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Err(err("database.warning_required")) });
    assert!(state.table_session(&key).unwrap().pending_warning.is_some());
    state.acknowledge_warning(&key);
    let DatabaseCommand::BrowseTable { ticket, request, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    assert!(request.acknowledged_warning);
    assert_eq!(request.filter, "fn_write()");
    let stmt_err = DbStatementError { error_code: "database.query_failed".to_owned(), message: "boom".to_owned(), ..Default::default() };
    let mut bad = sample_browse("q-e", Vec::new(), false, "fn_write()");
    bad.result.error = Some(stmt_err);
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(bad)) });
    assert!(matches!(&state.table_session(&key).unwrap().status, DbTableStatus::StatementError(_)));

    // Sort cycles Asc -> Desc -> None, applying each mark only when its result arrives.
    state.sort_table(&key, 1);
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    assert_eq!(state.table_session(&key).unwrap().sort, None);
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse("q-sa", vec![sample_row(1)], false, ""))) });
    assert_eq!(state.table_session(&key).unwrap().sort, Some(DbSort { column_index: 1, desc: false }));
    state.sort_table(&key, 1);
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse("q-sd", vec![sample_row(1)], false, ""))) });
    assert_eq!(state.table_session(&key).unwrap().sort, Some(DbSort { column_index: 1, desc: true }));
    state.sort_table(&key, 1);
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse("q-sn", vec![sample_row(1)], false, ""))) });
    assert_eq!(state.table_session(&key).unwrap().sort, None);
}

#[test]
fn count_cancel_stale_filter_fk_jump_close_session_not_found_and_lock() {
    let mut state = DatabaseState::default();
    let key = table_key("c1", "shop", "public", "orders");
    open_ready(&mut state, &key, "shop");

    // CountRows then filter changes -> old count answer dropped.
    state.count_rows(&key);
    let DatabaseCommand::CountRows { ticket: count_t, stop, .. } = state.commands.pop().unwrap() else { panic!("expected CountRows") };
    assert!(state.table_session(&key).unwrap().count.is_counting());
    state.browse_table(&key, "total > 10".to_owned());
    assert!(!state.table_session(&key).unwrap().count.is_counting());
    assert!(stop.blocking_recv().is_err(), "changing filter drops stop sender");
    assert!(!state.apply(DatabaseUpdate::RowsCounted { ticket: count_t, result: Ok(DbCountResult { rows: 99, error: None }) }));

    // Fresh count -> exact.
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed {
        ticket,
        result: Ok(Box::new(sample_browse("q-f", vec![sample_row(2)], false, "total > 10"))),
    });
    state.count_rows(&key);
    let DatabaseCommand::CountRows { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected CountRows") };
    state.apply(DatabaseUpdate::RowsCounted { ticket, result: Ok(DbCountResult { rows: 7, error: None }) });
    assert!(matches!(state.table_session(&key).unwrap().count, DbCountState::Exact(7)));

    // FK jump on an already-open tab sends fk_jump and updates applied_filter.
    let fk = DbFkJump {
        source_schema: "public".to_owned(),
        source_table: "items".to_owned(),
        foreign_key: "fk_order".to_owned(),
        values: vec![DbValue { kind: DbValueKind::Int, int_value: 5, ..Default::default() }],
    };
    state.open_table(key.clone(), Some(fk));
    let DatabaseCommand::BrowseTable { ticket, request, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    assert!(request.fk_jump.is_some());
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse("q-fk", vec![sample_row(5)], false, "id = 5"))) });
    assert_eq!(state.table_session(&key).unwrap().applied_filter, "id = 5");

    // session_not_found marks session closed and NEVER auto-re-runs.
    state.browse_table(&key, "x = 1".to_owned());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Err(err("database.session_not_found")) });
    assert!(state.table_session(&key).unwrap().session_closed);
    assert!(state.table_session(&key).unwrap().session_id.is_none());
    assert!(state.commands.is_empty());

    // Reopen, start a browse, close tab -> CancelQuery + CloseSession, late answer dropped.
    state.reload_table(&key);
    let DatabaseCommand::OpenSession { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
    state.apply(DatabaseUpdate::SessionOpened { ticket, result: Ok("sess-2".to_owned()) });
    let mut browse_t = 0;
    for cmd in std::mem::take(&mut state.commands) {
        if let DatabaseCommand::BrowseTable { ticket, .. } = cmd {
            browse_t = ticket;
        }
    }
    state.close_table(&key);
    let cmds = std::mem::take(&mut state.commands);
    assert!(cmds.iter().any(|c| matches!(c, DatabaseCommand::CancelQuery { session_id, .. } if session_id == "sess-2")));
    assert!(cmds.iter().any(|c| matches!(c, DatabaseCommand::CloseSession { session_id, .. } if session_id == "sess-2")));
    assert!(!state
        .apply(DatabaseUpdate::TableBrowsed { ticket: browse_t, result: Ok(Box::new(sample_browse("q-late", Vec::new(), false, ""))) }));

    // Vault lock closes open session and clears all table data.
    open_ready(&mut state, &key, "shop");
    assert!(state.table_session(&key).is_some());
    state.set_vault_locked(true);
    assert!(state.table_session(&key).is_none());
    assert!(state.commands.iter().any(|c| matches!(c, DatabaseCommand::CloseSession { .. })));
}

#[test]
fn closing_opening_tabs_remembers_tickets_and_closes_sessions_when_opened() {
    let mut state = DatabaseState::default();
    seed_list(&mut state, "ws-1", vec![conn("c1", DbEngine::Postgres, "shop")]);
    let mut open_tickets = Vec::new();
    for i in 0..16 {
        let key = table_key("c1", "shop", "public", &format!("t_{i}"));
        state.open_table(key.clone(), None);
        let DatabaseCommand::OpenSession { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
        open_tickets.push((i, ticket));
        state.close_table(&key);
        assert!(state.commands.is_empty(), "no session id yet to close");
    }
    assert_eq!(state.abandoned_opens.len(), 16);
    for (i, ticket) in open_tickets {
        let sid = format!("leaked-{i}");
        assert!(!state.apply(DatabaseUpdate::SessionOpened { ticket, result: Ok(sid.clone()) }));
        let Some(DatabaseCommand::CloseSession { session_id, .. }) = state.commands.pop() else {
            panic!("expected CloseSession for abandoned open {i}");
        };
        assert_eq!(session_id, sid);
    }
    assert!(state.abandoned_opens.is_empty());
}

#[test]
fn fk_jump_onto_opening_tab_keeps_tab_and_stores_pending_jump() {
    let mut state = DatabaseState::default();
    seed_list(&mut state, "ws-1", vec![conn("c1", DbEngine::Postgres, "shop")]);
    let key = table_key("c1", "shop", "public", "customers");
    state.open_table(key.clone(), None);
    let DatabaseCommand::OpenSession { ticket: open_t, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
    let fk = DbFkJump {
        source_schema: "public".to_owned(),
        source_table: "orders".to_owned(),
        foreign_key: "orders_customer_fk".to_owned(),
        values: vec![DbValue { kind: DbValueKind::Int, int_value: 42, ..Default::default() }],
    };
    state.open_table(key.clone(), Some(fk));
    assert!(state.commands.is_empty(), "must not send a second OpenSession");
    assert!(state.abandoned_opens.is_empty());
    state.apply(DatabaseUpdate::SessionOpened { ticket: open_t, result: Ok("sess-fk".to_owned()) });
    let cmds = std::mem::take(&mut state.commands);
    let browse = cmds.iter().find_map(|c| match c {
        DatabaseCommand::BrowseTable { request, .. } => Some(request),
        _ => None,
    });
    assert!(browse.is_some_and(|r| r.fk_jump.is_some()), "stored FK jump runs once session opens");
}

#[test]
fn in_flight_browse_blocks_second_browse_supports_cancel_and_defers_sort() {
    let mut state = DatabaseState::default();
    let key = table_key("c1", "shop", "public", "orders");
    open_ready(&mut state, &key, "shop");
    state.commands.clear();

    // Sort starts a browse, but sort mark stays None until the result succeeds.
    state.sort_table(&key, 1);
    assert_eq!(state.table_session(&key).unwrap().sort, None);
    let DatabaseCommand::BrowseTable { ticket: sort_t, request, .. } = state.commands.pop().unwrap() else {
        panic!("expected BrowseTable");
    };
    assert_eq!(request.sort_column_index, Some(1));

    // While running: second sort, filter, reload, and FK jump all do nothing.
    state.sort_table(&key, 0);
    state.browse_table(&key, "id = 9".to_owned());
    state.reload_table(&key);
    let fk = DbFkJump { source_schema: "public".to_owned(), source_table: "x".to_owned(), foreign_key: "f".to_owned(), values: Vec::new() };
    state.open_table(key.clone(), Some(fk));
    assert!(state.commands.is_empty());
    // Stop sends CancelQuery once.
    assert!(state.cancel_query(&key));
    assert!(matches!(state.commands.pop(), Some(DatabaseCommand::CancelQuery { .. })));
    assert!(!state.cancel_query(&key), "already canceling");
    // On failure, sort stays None (unchanged).
    state.apply(DatabaseUpdate::TableBrowsed { ticket: sort_t, result: Err(err("canceled")) });
    assert_eq!(state.table_session(&key).unwrap().sort, None);
    assert!(!state.table_session(&key).unwrap().canceling);

    // On success after warning confirmation, sort applies cleanly.
    state.sort_table(&key, 1);
    let DatabaseCommand::BrowseTable { ticket: warn_t, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket: warn_t, result: Err(err("database.warning_required")) });
    assert_eq!(state.table_session(&key).unwrap().sort, None);
    state.dismiss_warning(&key);
    assert_eq!(state.table_session(&key).unwrap().pending_sort, None);

    state.sort_table(&key, 1);
    let DatabaseCommand::BrowseTable { ticket: ok_t, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket: ok_t, result: Ok(Box::new(sample_browse("q-s", vec![sample_row(3)], false, ""))) });
    assert_eq!(state.table_session(&key).unwrap().sort, Some(DbSort { column_index: 1, desc: false }));
}

#[test]
fn failed_describe_table_records_describe_error() {
    let mut state = DatabaseState::default();
    let key = table_key("c1", "shop", "public", "orders");
    seed_list(&mut state, "ws-1", vec![conn("c1", DbEngine::Postgres, "shop")]);
    state.open_table(key.clone(), None);
    let DatabaseCommand::OpenSession { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
    state.apply(DatabaseUpdate::SessionOpened { ticket, result: Ok("sess-d".to_owned()) });
    for cmd in std::mem::take(&mut state.commands) {
        if let DatabaseCommand::DescribeTable { ticket, .. } = cmd {
            state.apply(DatabaseUpdate::TableDescribed { ticket, result: Err(err("database.query_failed")) });
        }
    }
    assert!(state.table_session(&key).unwrap().describe_error.is_some());
}
