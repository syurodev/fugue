//! Second fix-round model tests for table data sessions (FUG-531): fallback database routing,
//! stopgap refusal for non-empty database when unpinned, and `has_more` cleared on Stop or statement errors.

use fugue_hostlink::{
    DatabaseCommand, DatabaseUpdate, DbBrowseResponse, DbColumn, DbConnection, DbEngine, DbIdent, DbListing, DbObjectKind, DbResult,
    DbResultColumn, DbRow, DbStatementError, DbTableDescription, DbValue, DbValueKind, RpcFailure,
};

use crate::database_model::DatabaseState;
use crate::database_table::{DbTableKey, DbTableStatus};

fn seed_list(state: &mut DatabaseState, ws: &str, connections: Vec<DbConnection>) {
    state.asked(ws);
    let ticket = state.next_ticket();
    state.workspace(ws).list.begin(ticket);
    state.apply(DatabaseUpdate::Listed { ticket, result: Ok(DbListing { connections, details_withheld: false }) });
    state.commands.clear();
}

fn conn(id: &str, database: &str) -> DbConnection {
    DbConnection {
        id: id.to_owned(),
        name: id.to_owned(),
        engine: DbEngine::Postgres,
        database: database.to_owned(),
        ..DbConnection::draft()
    }
}

fn key(owner: u64, conn_id: &str, database: &str) -> DbTableKey {
    DbTableKey {
        owner,
        workspace_id: "ws-1".to_owned(),
        connection_id: conn_id.to_owned(),
        database: database.to_owned(),
        schema: "public".to_owned(),
        object: "orders".to_owned(),
    }
}

fn sample_browse(has_more: bool, error: Option<DbStatementError>) -> DbBrowseResponse {
    DbBrowseResponse {
        query_id: "q-1".to_owned(),
        applied_filter: String::new(),
        result: DbResult {
            columns: vec![DbResultColumn { name: "id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() }],
            rows: vec![DbRow { cells: vec![DbValue { kind: DbValueKind::Int, int_value: 1, ..Default::default() }] }],
            has_more,
            error,
            ..Default::default()
        },
        no_backslash_escapes: false,
    }
}

fn open_with_has_more(state: &mut DatabaseState, k: &DbTableKey) {
    seed_list(state, "ws-1", vec![conn(&k.connection_id, "shop")]);
    state.open_table(k.clone(), None);
    let DatabaseCommand::OpenSession { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
    state.apply(DatabaseUpdate::SessionOpened { ticket, result: Ok("sess-1".to_owned()) });
    for cmd in std::mem::take(&mut state.commands) {
        match cmd {
            DatabaseCommand::DescribeTable { ticket, .. } => {
                let desc = DbTableDescription {
                    schema: DbIdent::of("public".to_owned()),
                    name: DbIdent::of("orders".to_owned()),
                    kind: DbObjectKind::Table,
                    columns: vec![DbColumn { name: DbIdent::of("id".to_owned()), col_type: "bigint".to_owned(), ..Default::default() }],
                    estimated_rows: 100,
                    ..Default::default()
                };
                state.apply(DatabaseUpdate::TableDescribed { ticket, result: Ok(Box::new(desc)) });
            }
            DatabaseCommand::BrowseTable { ticket, .. } => {
                state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse(true, None))) });
            }
            _ => panic!("unexpected command"),
        }
    }
    assert!(state.table_session(k).unwrap().has_more);
}

#[test]
fn fallback_node_routes_with_empty_database_and_other_database_is_refused() {
    let mut state = DatabaseState::default();
    seed_list(&mut state, "ws-1", vec![conn("c1", "")]);

    let fallback = key(1, "c1", "");
    state.open_table(fallback, None);
    let DatabaseCommand::OpenSession { database, .. } = state.commands.pop().unwrap() else { panic!("expected OpenSession") };
    assert_eq!(database, "");

    let other = key(2, "c1", "analytics");
    state.open_table(other.clone(), None);
    assert!(state.commands.is_empty());
    assert!(matches!(
        &state.table_session(&other).unwrap().status,
        DbTableStatus::Failed(f) if f.message == "Set a database on this connection to open its tables."
    ));
}

#[test]
fn browse_error_cancel_and_statement_error_clear_has_more() {
    let mut state = DatabaseState::default();
    let k = key(1, "c1", "shop");
    open_with_has_more(&mut state, &k);

    // Stop / cancel on BrowseTable clears has_more.
    state.browse_table(&k, "id = 1".to_owned());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Err(RpcFailure { code: "canceled".to_owned() }) });
    assert!(!state.table_session(&k).unwrap().has_more);

    // StatementError on BrowseTable clears has_more.
    state.browse_table(&k, String::new());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse(true, None))) });
    assert!(state.table_session(&k).unwrap().has_more);

    state.browse_table(&k, "bad".to_owned());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    let stmt_err = DbStatementError { message: "boom".to_owned(), ..Default::default() };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse(false, Some(stmt_err)))) });
    assert!(!state.table_session(&k).unwrap().has_more);
}

#[test]
fn page_fetch_error_and_statement_error_clear_has_more() {
    let mut state = DatabaseState::default();
    let k = key(1, "c1", "shop");
    open_with_has_more(&mut state, &k);

    state.fetch_next_page(&k);
    let DatabaseCommand::FetchPage { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected FetchPage") };
    state.apply(DatabaseUpdate::PageFetched { ticket, result: Err(RpcFailure { code: "canceled".to_owned() }) });
    assert!(!state.table_session(&k).unwrap().has_more);

    // Restore has_more and verify StatementError on FetchPage clears it too.
    state.browse_table(&k, String::new());
    let DatabaseCommand::BrowseTable { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected BrowseTable") };
    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(sample_browse(true, None))) });
    assert!(state.table_session(&k).unwrap().has_more);

    state.fetch_next_page(&k);
    let DatabaseCommand::FetchPage { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected FetchPage") };
    let page = DbResult { error: Some(DbStatementError { message: "boom".to_owned(), ..Default::default() }), ..Default::default() };
    state.apply(DatabaseUpdate::PageFetched { ticket, result: Ok(Box::new(page)) });
    assert!(!state.table_session(&k).unwrap().has_more);
}

fn wide_row(n: usize) -> DbRow {
    let cell = |c: usize| DbValue { kind: DbValueKind::Text, text: format!("value-{n}-{c}"), ..Default::default() };
    DbRow { cells: (0..30).map(cell).collect() }
}

/// The view holds the rows while a page arrives: the rows already loaded must not be copied again.
#[test]
fn appending_a_page_keeps_the_loaded_rows_in_place() {
    let mut state = DatabaseState::default();
    let k = key(1, "c1", "shop");
    open_with_has_more(&mut state, &k);
    let mut slowest = std::time::Duration::ZERO;
    for page in 0..99 {
        let held = std::sync::Arc::clone(&state.table_session(&k).unwrap().rows);
        let first_cells = held[0].cells.as_ptr();
        state.fetch_next_page(&k);
        let DatabaseCommand::FetchPage { ticket, .. } = state.commands.pop().unwrap() else { panic!("expected FetchPage") };
        let rows = (0..500).map(|i| wide_row(page * 500 + i)).collect();
        let answer = DbResult { rows, has_more: true, ..Default::default() };
        let began = std::time::Instant::now();
        state.apply(DatabaseUpdate::PageFetched { ticket, result: Ok(Box::new(answer)) });
        slowest = slowest.max(began.elapsed());
        assert_eq!(state.table_session(&k).unwrap().rows[0].cells.as_ptr(), first_cells, "page {page} copied the loaded rows");
    }
    println!("slowest page append: {slowest:?}, rows: {}", state.table_session(&k).unwrap().rows.len());
}
