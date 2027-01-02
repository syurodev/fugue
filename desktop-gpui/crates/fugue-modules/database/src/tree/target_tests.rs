use super::*;

fn object() -> TreeTarget {
    TreeTarget::Object { id: "c".into(), database: "app".into(), schema: "public".into(), kind: DbObjectKind::Table, name: "users".into() }
}

#[test]
fn the_parents_of_a_place_are_opened_from_the_connection_down() {
    let schema = DbNodeKey::Schema { id: "c".into(), database: "app".into(), schema: "public".into() };
    let folder = DbNodeKey::Folder { id: "c".into(), database: "app".into(), schema: "public".into(), kind: DbObjectKind::Table };
    let connection = DbNodeKey::Connection { id: "c".into() };
    let database = DbNodeKey::Database { id: "c".into(), database: "app".into() };
    assert_eq!(object().parents(true), [connection.clone(), database, schema.clone(), folder.clone()]);
    // An engine with no level of databases opens none.
    assert_eq!(object().parents(false), [connection.clone(), schema, folder]);
    assert!(TreeTarget::Node(connection).parents(true).is_empty());
}

#[test]
fn fallback_database_keeps_empty_routing_name_and_reported_display() {
    use fugue_store::{DatabaseState, DbAuth, DbConnection, DbEngine, DbIdent, DbNodeContent, DbObject, DbSaveMode, DbSchema, DbScope};
    let mut state = DatabaseState::default();
    let conn = DbConnection {
        id: "c".into(),
        name: "pg".into(),
        engine: DbEngine::Postgres,
        host: "db.example.internal".into(),
        user: "app".into(),
        auth: DbAuth::UserPassword,
        save_mode: DbSaveMode::Forever,
        scope: DbScope::Global,
        ..DbConnection::default()
    };
    state.fake_list("w1", vec![conn]);
    let c_key = DbNodeKey::Connection { id: "c".into() };
    let db_key = DbNodeKey::Database { id: "c".into(), database: String::new() };
    let sc_key = DbNodeKey::Schema { id: "c".into(), database: String::new(), schema: "public".into() };
    let f_key = DbNodeKey::Folder { id: "c".into(), database: String::new(), schema: "public".into(), kind: DbObjectKind::Table };
    state.fake_node("w1", &c_key, Err("database.query_failed"));
    state.fake_open("w1", &c_key);
    state.fake_node(
        "w1",
        &db_key,
        Ok(DbNodeContent::Schemas {
            database_name: DbIdent { name: "postgres".into(), display: "postgres".into() },
            schemas: vec![DbSchema { name: DbIdent::of("public".into()), comment: String::new(), accessible: true }],
            warnings: vec![],
        }),
    );
    state.fake_open("w1", &db_key);
    state.fake_node(
        "w1",
        &sc_key,
        Ok(DbNodeContent::Objects {
            objects: vec![DbObject { name: DbIdent::of("orders".into()), kind: DbObjectKind::Table }],
            warnings: vec![],
        }),
    );
    state.fake_open("w1", &sc_key);
    state.fake_open("w1", &f_key);
    let rows = crate::tree::build::build(&state, "w1", "shop", "").rows;
    let obj = rows.into_iter().find_map(|row| match row.kind {
        crate::tree::row::Kind::Object(o) if o.name.exact == "orders" => Some(o),
        _ => None,
    });
    let Some(obj) = obj else { panic!("orders row missing") };
    assert_eq!(obj.database.name, "", "fallback node must route with empty database");
    assert_eq!(obj.database.display, "postgres", "reported database name stays for display");
}
