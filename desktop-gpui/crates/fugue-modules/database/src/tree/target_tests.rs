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
