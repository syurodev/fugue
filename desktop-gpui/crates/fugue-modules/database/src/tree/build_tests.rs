use fugue_store::{
    DatabaseState, DbAuth, DbConnection, DbEngine, DbIdent, DbNodeContent, DbNodeKey, DbObject, DbObjectKind, DbSaveMode, DbSchema,
    DbScope, DbWarning, DbWarningCode,
};

use super::*;
use crate::tree::row::{Kind, Row};

const WS: &str = "w1";

fn conn(id: &str, name: &str) -> DbConnection {
    DbConnection {
        id: id.into(),
        name: name.into(),
        engine: DbEngine::Postgres,
        host: "db.example.internal".into(),
        user: "app".into(),
        auth: DbAuth::UserPassword,
        save_mode: DbSaveMode::Forever,
        scope: DbScope::Global,
        env_label: "dev".into(),
        ..DbConnection::default()
    }
}

fn listed(connections: Vec<DbConnection>) -> DatabaseState {
    let mut state = DatabaseState::default();
    state.fake_list(WS, connections);
    state
}

fn one() -> DatabaseState {
    listed(vec![conn("c", "orders-db")])
}

fn connection(id: &str) -> DbNodeKey {
    DbNodeKey::Connection { id: id.into() }
}

fn database(name: &str) -> DbNodeKey {
    DbNodeKey::Database { id: "c".into(), database: name.into() }
}

fn schema(database: &str, name: &str) -> DbNodeKey {
    DbNodeKey::Schema { id: "c".into(), database: database.into(), schema: name.into() }
}

fn folder(database: &str, schema: &str, kind: DbObjectKind) -> DbNodeKey {
    DbNodeKey::Folder { id: "c".into(), database: database.into(), schema: schema.into(), kind }
}

fn databases(names: &[&str]) -> DbNodeContent {
    DbNodeContent::Databases(names.iter().map(|name| DbIdent::of((*name).into())).collect())
}

fn usable(name: &str) -> DbSchema {
    DbSchema { name: DbIdent::of(name.into()), comment: String::new(), accessible: true }
}

fn schemas(list: Vec<DbSchema>, warnings: Vec<DbWarning>) -> DbNodeContent {
    DbNodeContent::Schemas { database_name: DbIdent::of("app".into()), schemas: list, warnings }
}

fn object(kind: DbObjectKind, name: &str) -> DbObject {
    DbObject { name: DbIdent::of(name.into()), kind }
}

fn objects(list: Vec<DbObject>, warnings: Vec<DbWarning>) -> DbNodeContent {
    DbNodeContent::Objects { objects: list, warnings }
}

/// A node read and open.
fn unfolded(state: &mut DatabaseState, key: DbNodeKey, content: DbNodeContent) {
    state.fake_node(WS, &key, Ok(content));
    state.fake_open(WS, &key);
}

/// A PostgreSQL connection read down to the objects of `public`.
fn deep() -> DatabaseState {
    use DbObjectKind::{Function, Table, View};
    let mut state = one();
    unfolded(&mut state, connection("c"), databases(&["app"]));
    unfolded(&mut state, database("app"), schemas(vec![usable("public")], vec![]));
    let list = vec![object(Function, "total"), object(Table, "users"), object(View, "open_orders"), object(Table, "orders")];
    unfolded(&mut state, schema("app", "public"), objects(list, vec![]));
    state
}

fn rows(state: &DatabaseState, filter: &str) -> Vec<Row> {
    build(state, WS, "shop", filter).rows
}

/// Each row as its depth, its words and whether it is unfolded.
fn said(state: &DatabaseState, filter: &str) -> Vec<String> {
    let line = |row: &Row| {
        let words = match &row.kind {
            Kind::Group(title) => title.to_string(),
            Kind::Connection(c) => c.name.shown.to_string(),
            Kind::Node(n) => n.name.shown.to_string(),
            Kind::Folder { kind, count, .. } => format!("{} {count}", super::super::row::folder(*kind).0),
            Kind::Object(o) => o.name.shown.to_string(),
            Kind::Loading => "loading".into(),
            Kind::Failed(f) => format!("failed {:?}", f.fix),
            Kind::Note(words) => format!("note {words}"),
        };
        let mark = match row.open {
            Some(true) => "v ",
            Some(false) => "> ",
            None => "",
        };
        format!("{}{mark}{words}", "  ".repeat(usize::from(row.depth)))
    };
    rows(state, filter).iter().map(line).collect()
}

#[test]
fn a_closed_node_shows_nothing_of_what_was_read() {
    let mut state = one();
    assert_eq!(said(&state, ""), ["Global", "> orders-db"]);
    state.fake_node(WS, &connection("c"), Ok(databases(&["app"])));
    assert_eq!(said(&state, ""), ["Global", "> orders-db"]);
}

#[test]
fn one_level_unfolds_at_a_time_and_objects_stand_in_folders_by_kind() {
    let mut state = one();
    state.fake_open(WS, &connection("c"));
    state.fake_reading(WS, &connection("c"));
    assert_eq!(said(&state, ""), ["Global", "v orders-db", "  loading"]);
    let mut state = deep();
    assert_eq!(
        said(&state, ""),
        ["Global", "v orders-db", "  v app", "    v public", "      > Tables 2", "      > Views 1", "      > Functions 1"]
    );
    state.fake_open(WS, &folder("app", "public", DbObjectKind::Table));
    let shown = said(&state, "");
    assert_eq!(shown[4..8], ["      v Tables 2", "        users", "        orders", "      > Views 1"]);
}

#[test]
fn a_schema_the_user_may_not_use_does_not_unfold() {
    let mut state = one();
    unfolded(&mut state, connection("c"), databases(&["app"]));
    let closed = DbSchema { accessible: false, ..usable("payroll") };
    unfolded(&mut state, database("app"), schemas(vec![closed], vec![]));
    unfolded(&mut state, schema("app", "payroll"), objects(vec![object(DbObjectKind::Table, "salaries")], vec![]));
    assert_eq!(said(&state, ""), ["Global", "v orders-db", "  v app", "    payroll"]);
    let Kind::Node(node) = &rows(&state, "")[3].kind else { panic!("expected the schema") };
    assert!(node.blocked);
}

#[test]
fn mysql_has_its_schemas_directly_under_the_connection() {
    let mysql = DbConnection { engine: DbEngine::MySql, ..conn("c", "shop-mysql") };
    let mut state = listed(vec![mysql]);
    unfolded(&mut state, connection("c"), schemas(vec![usable("shop")], vec![]));
    assert_eq!(said(&state, ""), ["Global", "v shop-mysql", "  > shop"]);
    assert_eq!(rows(&state, "")[2].node(), Some(schema("", "shop")));
}

#[test]
fn a_connection_with_no_listed_database_has_the_one_the_server_opens() {
    let mut state = one();
    unfolded(&mut state, connection("c"), databases(&[]));
    assert_eq!(said(&state, ""), ["Global", "v orders-db", "  > Default database"]);
    state.fake_node(WS, &database(""), Ok(schemas(vec![], vec![])));
    assert_eq!(said(&state, "")[2], "  > app");
}

#[test]
fn a_failed_node_says_so_in_place_and_keeps_what_it_held() {
    let mut state = listed(vec![conn("c", "orders-db"), conn("d", "reports-db")]);
    state.fake_open(WS, &connection("c"));
    state.fake_node(WS, &connection("c"), Err("database.unreachable"));
    unfolded(&mut state, connection("d"), databases(&["app"]));
    assert_eq!(said(&state, ""), ["Global", "v orders-db", "  failed Retry", "v reports-db", "  > app"]);
    state.fake_node(WS, &connection("d"), Err("database.timeout"));
    assert_eq!(said(&state, "")[3..], ["v reports-db", "  failed Retry", "  > app"]);
}

#[test]
fn what_puts_a_failure_right_follows_how_the_password_is_saved() {
    let fix = |save_mode, code| {
        let mut state = listed(vec![DbConnection { save_mode, ..conn("c", "orders-db") }]);
        state.fake_open(WS, &connection("c"));
        state.fake_node(WS, &connection("c"), Err(code));
        said(&state, "")[2].trim().to_owned()
    };
    assert_eq!(fix(DbSaveMode::Never, "database.password_required"), "failed Password");
    assert_eq!(fix(DbSaveMode::Never, "database.auth_failed"), "failed Password");
    assert_eq!(fix(DbSaveMode::Never, "database.unreachable"), "failed Retry");
    assert_eq!(fix(DbSaveMode::Forever, "database.password_required"), "failed Edit");
    assert_eq!(fix(DbSaveMode::Forever, "database.auth_failed"), "failed Retry");
}

#[test]
fn what_the_host_cannot_list_is_said_with_nothing_to_press() {
    let mut state = one();
    state.fake_open(WS, &connection("c"));
    state.fake_node(WS, &connection("c"), Err("unimplemented"));
    assert_eq!(said(&state, "")[2..], ["  note Fugue cannot show this yet."]);
    let mut mysql = listed(vec![DbConnection { engine: DbEngine::MySql, ..conn("c", "shop-mysql") }]);
    mysql.fake_open(WS, &connection("c"));
    mysql.fake_node(WS, &connection("c"), Err("unimplemented"));
    assert_eq!(said(&mysql, "")[2..], ["  note Browsing MySQL is not available yet."]);
}

#[test]
fn an_empty_list_and_its_warnings_are_rows_of_their_node() {
    let mut state = one();
    unfolded(&mut state, connection("c"), databases(&["app"]));
    let warning = |code, schema: &str, object: &str| DbWarning { code, schema: schema.into(), object: object.into() };
    unfolded(&mut state, database("app"), schemas(vec![], vec![]));
    assert_eq!(said(&state, "")[3], "    note No schemas shown");

    let noted = vec![warning(DbWarningCode::PermissionDenied, "public", ""), warning(DbWarningCode::Truncated, "", "")];
    unfolded(&mut state, database("app"), schemas(vec![usable("public")], noted));
    unfolded(&mut state, schema("app", "public"), objects(vec![], vec![warning(DbWarningCode::Truncated, "public", "")]));
    assert_eq!(
        said(&state, "")[3..],
        ["    v public", "      note No objects", "      note More exist than are shown", "    note More exist than are shown"]
    );
    let all = rows(&state, "");
    let Kind::Node(public) = &all[3].kind else { panic!("expected the schema") };
    assert!(public.note.is_some(), "the warning that names the schema is on its row");

    let named = vec![warning(DbWarningCode::PermissionDenied, "public", "users")];
    let list = vec![object(DbObjectKind::Table, "users"), object(DbObjectKind::Table, "orders")];
    unfolded(&mut state, schema("app", "public"), objects(list, named));
    state.fake_open(WS, &folder("app", "public", DbObjectKind::Table));
    let noted: Vec<bool> = rows(&state, "")
        .iter()
        .filter_map(|row| match &row.kind {
            Kind::Object(o) => Some(o.note.is_some()),
            _ => None,
        })
        .collect();
    assert_eq!(noted, [true, false]);
}

#[test]
fn connections_stand_in_their_scope_sorted_by_name() {
    let here = |id: &str, name: &str| DbConnection { scope: DbScope::Workspace, workspace_id: WS.into(), ..conn(id, name) };
    let state = listed(vec![conn("1", "zeta"), here("2", "beta"), conn("3", "Alpha"), here("4", "acme")]);
    assert_eq!(said(&state, ""), ["Global", "> Alpha", "> zeta", "Workspace \u{b7} shop", "> acme", "> beta"]);
    let only_here = listed(vec![here("2", "beta")]);
    assert_eq!(said(&only_here, "")[0], "Workspace \u{b7} shop", "an empty group is left out");
}

#[test]
fn a_locked_vault_leaves_names_that_do_not_unfold() {
    let mut state = deep();
    state.fake_lock();
    let shown = said(&state, "");
    assert_eq!(shown, ["note The vault is locked: only names are shown.", "Global", "orders-db"]);
}

#[test]
fn a_filter_keeps_the_parents_of_a_match_and_opens_nothing() {
    let state = deep();
    assert_eq!(said(&state, "").len(), 7);
    assert_eq!(said(&state, " ORD")[4..], ["      Tables 2", "        orders", "      Views 1", "        open_orders"]);
    assert_eq!(said(&state, " -DB")[..3], ["Global", "v orders-db", "  v app"], "only its own name matches: it stands as the tree has it");
    assert_eq!(
        said(&state, "user"),
        ["Global", "orders-db", "  app", "    public", "      Tables 2", "        users"],
        "the parents of a match stand unfolded with no fold of their own"
    );
    assert!(!state.is_open(WS, &folder("app", "public", DbObjectKind::Table)));
}

#[test]
fn a_match_by_its_own_name_stands_as_the_tree_has_it() {
    let state = deep();
    assert_eq!(
        said(&state, "public"),
        ["Global", "orders-db", "  app", "    v public", "      > Tables 2", "      > Views 1", "      > Functions 1"]
    );
    let mut closed = listed(vec![conn("c", "orders-db")]);
    closed.fake_node(WS, &connection("c"), Ok(databases(&["app"])));
    assert_eq!(said(&closed, "orders"), ["Global", "> orders-db"]);
    // What was read counts though its node is closed.
    assert_eq!(said(&closed, "app"), ["Global", "orders-db", "  > app"]);
}

#[test]
fn a_filter_looks_only_at_what_is_loaded_and_says_so() {
    assert_eq!(said(&one(), "users"), ["note No match in what is loaded"]);
    let mut locked = one();
    locked.fake_lock();
    assert_eq!(said(&locked, "users"), ["note The vault is locked: only names are shown.", "note No match in what is loaded"]);
    // A list that failed keeps its retry beside the words.
    let mut failed = one();
    failed.fake_list_failed(WS, "unavailable");
    let shown = said(&failed, "users");
    assert_eq!(shown, ["failed Retry", "note No match in what is loaded"]);
}

#[test]
fn nothing_to_list_is_told_apart_from_a_list_not_read() {
    assert_eq!(build(&DatabaseState::default(), WS, "", "").blank, Some(Blank::Reading));
    let mut state = listed(vec![]);
    assert_eq!(build(&state, WS, "", "").blank, Some(Blank::NoConnections));
    // Read again, an empty workspace is still empty.
    state.fake_listing(WS);
    assert_eq!(build(&state, WS, "", "").blank, Some(Blank::NoConnections));
}

#[test]
fn a_schema_with_kinds_this_version_does_not_know_says_so() {
    let mut state = deep();
    let other = "note Some objects are of a kind this version does not show.";
    unfolded(&mut state, schema("app", "public"), objects(vec![object(DbObjectKind::Unknown, "x")], vec![]));
    assert_eq!(said(&state, "")[4..], [format!("      {other}")]);
    let both = vec![object(DbObjectKind::Unknown, "x"), object(DbObjectKind::Table, "users")];
    unfolded(&mut state, schema("app", "public"), objects(both, vec![]));
    assert_eq!(said(&state, "")[4..], ["      > Tables 1".to_owned(), format!("      {other}")]);
}

#[test]
fn a_user_who_may_connect_but_not_list_still_has_the_default_database() {
    let failed = |code| {
        let mut state = one();
        state.fake_open(WS, &connection("c"));
        state.fake_node(WS, &connection("c"), Err(code));
        said(&state, "")[2..].to_vec()
    };
    assert_eq!(failed("database.query_failed"), ["  failed Retry", "  > Default database"]);
    assert_eq!(failed("database.unreachable"), ["  failed Retry"]);
    // MySQL has no database level: there is no default database to offer.
    let mut state = listed(vec![DbConnection { engine: DbEngine::MySql, ..conn("c", "shop") }]);
    state.fake_open(WS, &connection("c"));
    state.fake_node(WS, &connection("c"), Err("database.query_failed"));
    assert_eq!(said(&state, "")[2..], ["  failed Retry"]);
}

#[test]
fn a_row_says_what_it_is_to_a_screen_reader() {
    let mut state = listed(vec![DbConnection { env_label: "prod".into(), ..conn("c", "orders-db") }]);
    let spoken = |state: &DatabaseState| -> Vec<String> { rows(state, "").iter().map(|row| row.spoken().to_string()).collect() };
    assert_eq!(spoken(&state)[1], "orders-db, PostgreSQL connection, prod");
    unfolded(&mut state, connection("c"), databases(&["app"]));
    let closed = DbSchema { accessible: false, ..usable("payroll") };
    unfolded(&mut state, database("app"), schemas(vec![closed, usable("public")], vec![]));
    unfolded(&mut state, schema("app", "public"), objects(vec![object(DbObjectKind::MaterializedView, "totals")], vec![]));
    state.fake_open(WS, &folder("app", "public", DbObjectKind::MaterializedView));
    let said = spoken(&state);
    assert_eq!(said[2], "app, database");
    assert!(said[3].starts_with("payroll, schema, no access"), "{said:?}");
    assert_eq!(said[4..], ["public, schema", "Materialized Views, folder, 1", "totals, materialized view"]);
}

#[test]
fn a_count_has_a_separator_between_its_thousands() {
    let grouped = crate::tree::row::grouped;
    assert_eq!([0, 999, 1_000, 10_000, 1_234_567].map(grouped), ["0", "999", "1,000", "10,000", "1,234,567"]);
}

#[test]
fn names_that_hold_separators_or_repeat_never_share_a_key() {
    let mut state = one();
    unfolded(&mut state, connection("c"), databases(&["a:b", "a"]));
    unfolded(&mut state, database("a:b"), schemas(vec![usable("c")], vec![]));
    unfolded(&mut state, database("a"), schemas(vec![usable("b:c")], vec![]));
    let twice = vec![object(DbObjectKind::Function, "f"), object(DbObjectKind::Function, "f")];
    unfolded(&mut state, schema("a", "b:c"), objects(twice, vec![]));
    state.fake_open(WS, &folder("a", "b:c", DbObjectKind::Function));
    let keys: Vec<_> = rows(&state, "").iter().map(|row| row.key.clone()).collect();
    let unique: std::collections::HashSet<_> = keys.iter().collect();
    assert_eq!(unique.len(), keys.len(), "{keys:?}");
}

#[test]
fn ten_thousand_objects_are_one_row_each_and_none_while_their_folder_is_closed() {
    let mut state = deep();
    let many = (0..10_000).map(|n| object(DbObjectKind::Table, &format!("t_{n:05}"))).collect();
    state.fake_node(WS, &schema("app", "public"), Ok(objects(many, vec![])));
    assert_eq!(rows(&state, "").len(), 5);
    state.fake_open(WS, &folder("app", "public", DbObjectKind::Table));
    assert_eq!(rows(&state, "").len(), 10_005);
}

#[test]
fn two_warnings_of_one_list_are_two_rows_and_a_repeated_one_is_one() {
    let warning = |code| DbWarning { code, schema: "public".into(), object: String::new() };
    let codes = [DbWarningCode::PermissionDenied, DbWarningCode::NotVisible, DbWarningCode::PermissionDenied];
    let mut state = one();
    unfolded(&mut state, connection("c"), databases(&["app"]));
    unfolded(&mut state, database("app"), schemas(vec![usable("public")], vec![]));
    unfolded(&mut state, schema("app", "public"), objects(vec![], codes.into_iter().map(warning).collect()));
    let keys: Vec<SharedString> = rows(&state, "").into_iter().map(|row| row.key).collect();
    let told: Vec<&SharedString> = keys.iter().filter(|key| key.starts_with("warning:")).collect();
    assert_eq!(told.len(), 2, "{keys:?}");
    assert_ne!(told[0], told[1], "a row is drawn by its key");
}
