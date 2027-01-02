//! Sample table workbench state for offscreen Dark/Light screenshots (FUG-531).

use fugue_hostlink::{
    DatabaseCommand, DatabaseUpdate, DbBrowseResponse, DbColumn, DbConnection, DbEngine, DbForeignKey, DbIdent, DbListing, DbObjectKind,
    DbResult, DbResultColumn, DbRow, DbTableDescription, DbValue, DbValueKind,
};
use gpui::Context;

use crate::database::DatabaseStore;
use crate::database_table::DbTableKey;

fn text_val(s: &str) -> DbValue {
    DbValue { kind: DbValueKind::Text, text: s.to_owned(), ..Default::default() }
}

fn int_val(n: i64) -> DbValue {
    DbValue { kind: DbValueKind::Int, int_value: n, ..Default::default() }
}

fn num_val(s: &str) -> DbValue {
    DbValue { kind: DbValueKind::Decimal, text: s.to_owned(), ..Default::default() }
}

fn null_val() -> DbValue {
    DbValue { kind: DbValueKind::Null, ..Default::default() }
}

fn orders_desc() -> DbTableDescription {
    DbTableDescription {
        schema: DbIdent::of("public".to_owned()),
        name: DbIdent::of("orders".to_owned()),
        kind: DbObjectKind::Table,
        columns: vec![
            DbColumn { name: DbIdent::of("id".to_owned()), col_type: "bigint".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("customer_id".to_owned()), col_type: "bigint".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("status".to_owned()), col_type: "text".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("total".to_owned()), col_type: "numeric(10,2)".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("note".to_owned()), col_type: "text".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("payload".to_owned()), col_type: "bytea".to_owned(), ..Default::default() },
            DbColumn { name: DbIdent::of("created_at".to_owned()), col_type: "timestamptz".to_owned(), ..Default::default() },
        ],
        foreign_keys: vec![DbForeignKey {
            name: "orders_customer_fk".to_owned(),
            outgoing: true,
            schema: DbIdent::of("public".to_owned()),
            table: DbIdent::of("orders".to_owned()),
            columns: vec![DbIdent::of("customer_id".to_owned())],
            ref_schema: DbIdent::of("public".to_owned()),
            ref_table: DbIdent::of("customers".to_owned()),
            ref_columns: vec![DbIdent::of("id".to_owned())],
            ..Default::default()
        }],
        estimated_rows: 12_480,
        ..Default::default()
    }
}

fn orders_browse() -> DbBrowseResponse {
    let columns = vec![
        DbResultColumn { name: "id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() },
        DbResultColumn { name: "customer_id".to_owned(), type_name: "bigint".to_owned(), ..Default::default() },
        DbResultColumn { name: "status".to_owned(), type_name: "text".to_owned(), ..Default::default() },
        DbResultColumn { name: "total".to_owned(), type_name: "numeric(10,2)".to_owned(), ..Default::default() },
        DbResultColumn { name: "note".to_owned(), type_name: "text".to_owned(), ..Default::default() },
        DbResultColumn { name: "payload".to_owned(), type_name: "bytea".to_owned(), ..Default::default() },
        DbResultColumn { name: "created_at".to_owned(), type_name: "timestamptz".to_owned(), ..Default::default() },
    ];
    let rows = vec![
        DbRow {
            cells: vec![
                int_val(10482),
                int_val(319),
                text_val("paid"),
                num_val("149.00"),
                text_val("Priority shipping requested"),
                DbValue { kind: DbValueKind::Binary, text: "89504e470d0a1a0a".to_owned(), length: 248, ..Default::default() },
                text_val("2027-01-02 11:42:08+07"),
            ],
        },
        DbRow {
            cells: vec![
                int_val(10481),
                int_val(204),
                text_val("paid"),
                num_val("82.50"),
                text_val(""), // empty string pill, distinct from NULL
                DbValue { kind: DbValueKind::Binary, text: "deadbeef0102".to_owned(), length: 6, ..Default::default() },
                text_val("2027-01-02 11:18:22+07"),
            ],
        },
        DbRow {
            cells: vec![
                int_val(10480),
                null_val(), // NULL FK: no jump arrow
                text_val("pending"),
                num_val("1,240.99"),
                null_val(),
                null_val(),
                text_val("2027-01-02 10:55:10+07"),
            ],
        },
        DbRow {
            cells: vec![
                int_val(10479),
                int_val(118),
                text_val("paid"),
                num_val("19.95"),
                DbValue {
                    kind: DbValueKind::Text,
                    text: "Gift wrap message truncated at 64 KiB boundary...".to_owned(),
                    length: 68_420,
                    truncated: true,
                    ..Default::default()
                },
                DbValue { kind: DbValueKind::Binary, text: "00ffab12cd34".to_owned(), length: 1024, ..Default::default() },
                text_val("2027-01-02 09:31:45+07"),
            ],
        },
        DbRow {
            cells: vec![
                int_val(10478),
                int_val(319),
                text_val("refunded"),
                num_val("45.00"),
                text_val("Customer cancelled before dispatch"),
                DbValue { kind: DbValueKind::Binary, text: String::new(), length: 0, ..Default::default() },
                text_val("2027-01-01 21:07:33+07"),
            ],
        },
        DbRow {
            cells: vec![
                int_val(10477),
                int_val(412),
                text_val("paid"),
                num_val("310.20"),
                text_val("Leave at reception"),
                DbValue { kind: DbValueKind::Binary, text: "cafebabe".to_owned(), length: 4, ..Default::default() },
                text_val("2027-01-01 18:14:02+07"),
            ],
        },
    ];
    DbBrowseResponse {
        query_id: "shot-q-1".to_owned(),
        applied_filter: "status = 'paid'".to_owned(),
        result: DbResult { columns, rows, has_more: true, duration_ms: 14, ..Default::default() },
        no_backslash_escapes: false,
    }
}

/// Creates a `DatabaseStore` whose watched handle never disconnects, for clean offscreen screenshots.
pub fn database_table_store() -> DatabaseStore {
    let (host, rx) = fugue_hostlink::Handle::watched();
    std::mem::forget(rx);
    DatabaseStore::new(Some(host))
}

/// Seeds a PostgreSQL connection and fills any open table session commands for screenshots.
pub fn database_table_scene(store: &mut DatabaseStore, workspace_id: &str, cx: &mut Context<DatabaseStore>) {
    let conn = DbConnection {
        id: "conn-pg".to_owned(),
        name: "production-read".to_owned(),
        engine: DbEngine::Postgres,
        database: "shop".to_owned(),
        env_label: "stg".to_owned(),
        ..DbConnection::draft()
    };
    store.run(cx, |state| {
        state.asked(workspace_id);
        let ticket = state.next_ticket();
        state.workspace(workspace_id).list.begin(ticket);
        state.apply(DatabaseUpdate::Listed { ticket, result: Ok(DbListing { connections: vec![conn], details_withheld: false }) });
        state.commands.clear();
    });
}

/// Answers pending table commands queued on `store` with realistic sample data.
pub fn database_table_answer(store: &mut DatabaseStore, key: &DbTableKey, cx: &mut Context<DatabaseStore>) {
    store.run(cx, |state| {
        state.tables.remove(key);
        state.open_table(key.clone(), None);
        let open_t = state.commands.drain(..).find_map(|c| match c {
            DatabaseCommand::OpenSession { ticket, .. } => Some(ticket),
            _ => None,
        });
        if let Some(ticket) = open_t {
            state.apply(DatabaseUpdate::SessionOpened { ticket, result: Ok("shot-sess-1".to_owned()) });
        }
        for cmd in std::mem::take(&mut state.commands) {
            match cmd {
                DatabaseCommand::DescribeTable { ticket, .. } => {
                    state.apply(DatabaseUpdate::TableDescribed { ticket, result: Ok(Box::new(orders_desc())) });
                }
                DatabaseCommand::BrowseTable { ticket, .. } => {
                    state.apply(DatabaseUpdate::TableBrowsed { ticket, result: Ok(Box::new(orders_browse())) });
                }
                _ => {}
            }
        }
    });
}
