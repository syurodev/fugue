//! The tree: what is read, when, and what a refresh does.

use fugue_hostlink::{DbEngine, DbIdent, DbNodeRead, DbSave, DbSecrets};

use super::*;
use crate::database_test_support::*;

fn database_key(id: &str) -> DbNodeKey {
    DbNodeKey::Database { id: id.to_owned(), database: "app".to_owned() }
}

fn got(state: &mut DatabaseState, connection: DbConnection) {
    let ticket = only_ticket(state);
    state.apply(DatabaseUpdate::Got { ticket, result: Ok(Box::new(connection)) });
}

#[test]
fn looking_reads_nothing_and_a_node_is_read_once() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    assert_eq!(state.node_status(W1, &schema_key("a")), &DbStatus::NotRead);
    assert!(state.node(W1, &schema_key("a")).is_none() && sent(&mut state).is_empty());

    state.open(W1, &schema_key("a"));
    state.open(W1, &schema_key("a"));
    let (ticket, read) = node_read(&mut state);
    assert_eq!(read, DbNodeRead::Objects { id: "a".to_owned(), database: "app".to_owned(), schema: "public".to_owned() });
    answer_node(&mut state, ticket, Ok(no_objects()));
    state.close(W1, &schema_key("a"));
    state.open(W1, &schema_key("a"));
    assert!(sent(&mut state).is_empty(), "it is there already");
}

#[test]
fn a_node_opens_by_its_names_alone_and_a_folder_reads_its_schema() {
    let mut state = DatabaseState::default();
    let folder =
        DbNodeKey::Folder { id: "a".to_owned(), database: "app".to_owned(), schema: "public".to_owned(), kind: Default::default() };
    state.open(W1, &folder);
    let (_, read) = node_read(&mut state);
    assert!(matches!(read, DbNodeRead::Objects { .. }));
    assert!(state.is_open(W1, &folder) && state.is_open(W1, &schema_key("a")));
}

#[test]
fn a_connection_node_asks_for_its_record_once_and_then_by_engine() {
    let mut state = DatabaseState::default();
    for (id, engine, database) in [("pg", DbEngine::Postgres, ""), ("my", DbEngine::MySql, "shop")] {
        state.open(W1, &connection_key(id));
        state.open(W1, &connection_key(id));
        state.read_connection(W1, id);
        assert_eq!(state.node_status(W1, &connection_key(id)), &DbStatus::Loading);
        got(&mut state, DbConnection { engine, database: database.to_owned(), ..conn(id) });
        let (_, read) = node_read(&mut state);
        match engine {
            DbEngine::MySql => assert_eq!(read, DbNodeRead::Schemas { id: id.to_owned(), database: String::new() }),
            _ => assert_eq!(read, DbNodeRead::Databases { id: id.to_owned() }),
        }
    }
    state.open(W1, &connection_key("pinned"));
    got(&mut state, DbConnection { database: "app".to_owned(), ..conn("pinned") });
    assert!(sent(&mut state).is_empty());
    let only = DbNodeContent::Databases(vec![DbIdent::of("app".to_owned())]);
    assert_eq!(state.node(W1, &connection_key("pinned")).unwrap().value(), Some(&only));
}

#[test]
fn a_connection_that_cannot_be_read_fails_its_node() {
    let mut state = DatabaseState::default();
    state.open(W1, &connection_key("a"));
    let ticket = only_ticket(&mut state);
    state.apply(DatabaseUpdate::Got { ticket, result: Err(refused("database.not_found")) });
    assert_eq!(state.node_status(W1, &connection_key("a")), &DbStatus::Failed(failure("database.not_found", DbOp::Read)));
    // Opening it again is the retry.
    state.open(W1, &connection_key("a"));
    got(&mut state, conn("a"));
    assert!(matches!(node_read(&mut state).1, DbNodeRead::Databases { .. }));
}

#[test]
fn a_refresh_reads_again_what_is_open_and_forgets_what_is_closed() {
    let mut state = DatabaseState::default();
    for key in [database_key("a"), schema_key("a")] {
        state.open(W1, &key);
        let (ticket, _) = node_read(&mut state);
        answer_node(&mut state, ticket, Ok(no_objects()));
    }
    state.close(W1, &schema_key("a"));

    state.refresh(W1, &database_key("a"));
    state.refresh(W1, &database_key("a"));
    assert!(state.is_refreshing(W1, &database_key("a")));
    let command = only(&mut state);
    let DatabaseCommand::Refresh { ticket, database, schema, .. } = command else { panic!("expected a refresh") };
    assert_eq!((database.as_str(), schema.as_str()), ("app", ""));

    state.apply(DatabaseUpdate::Refreshed { ticket, result: Ok(()) });
    let (_, read) = node_read(&mut state);
    assert!(matches!(read, DbNodeRead::Schemas { .. }));
    let node = state.node(W1, &database_key("a")).unwrap();
    assert_eq!((node.status(), node.value()), (&DbStatus::Loading, Some(&no_objects())), "it keeps what it shows");
    assert!(state.node(W1, &schema_key("a")).is_none() && !state.is_refreshing(W1, &database_key("a")));
}

#[test]
fn a_refresh_during_a_read_reads_once_more_and_drops_the_answer_on_the_way() {
    let mut state = DatabaseState::default();
    state.open(W1, &schema_key("a"));
    let (before, _) = node_read(&mut state);
    state.refresh(W1, &schema_key("a"));
    let refresh = only_ticket(&mut state);
    state.apply(DatabaseUpdate::Refreshed { ticket: refresh, result: Ok(()) });
    assert!(sent(&mut state).is_empty(), "one read at a time");
    answer_node(&mut state, before, Ok(no_objects()));
    let (after, _) = node_read(&mut state);
    assert_ne!(before, after);
    assert!(state.node(W1, &schema_key("a")).unwrap().value().is_none());
}

#[test]
fn a_failed_read_or_refresh_keeps_what_the_node_shows() {
    let mut state = DatabaseState::default();
    state.open(W1, &schema_key("a"));
    let (ticket, _) = node_read(&mut state);
    answer_node(&mut state, ticket, Ok(no_objects()));
    state.refresh(W1, &schema_key("a"));
    let refresh = only_ticket(&mut state);
    state.apply(DatabaseUpdate::Refreshed { ticket: refresh, result: Err(refused("database.unreachable")) });
    let node = state.node(W1, &schema_key("a")).unwrap();
    assert_eq!(node.status(), &DbStatus::Failed(failure("database.unreachable", DbOp::Read)));
    assert_eq!(node.value(), Some(&no_objects()));
}

#[test]
fn a_password_retries_what_failed_for_lack_of_it() {
    let mut state = DatabaseState::default();
    state.open(W1, &schema_key("a"));
    let (ticket, _) = node_read(&mut state);
    answer_node(&mut state, ticket, Err(refused("database.password_required")));
    let write = state.provide_password(W1, "a", DbSecrets::default()).unwrap();
    sent(&mut state);
    state.apply(DatabaseUpdate::Written { ticket: write, result: Ok(None) });
    assert!(matches!(node_read(&mut state).1, DbNodeRead::Objects { .. }));
}

#[test]
fn a_write_reaches_a_tree_that_was_opened_by_names_alone() {
    let mut state = DatabaseState::default();
    state.open(W1, &schema_key("a"));
    let (before, _) = node_read(&mut state);
    let save = state.save(W1, DbSave { connection: conn("a"), ..DbSave::default() }).unwrap();
    sent(&mut state);
    state.apply(DatabaseUpdate::Written { ticket: save, result: Ok(Some(Box::new(conn("a")))) });
    let (after, _) = node_read(&mut state);
    assert_ne!(before, after, "read with the old settings");

    let delete = state.delete(W1, "a").unwrap();
    sent(&mut state);
    state.apply(DatabaseUpdate::Written { ticket: delete, result: Ok(None) });
    assert!(state.node(W1, &schema_key("a")).is_none() && !state.is_open(W1, &schema_key("a")));
}

#[test]
fn a_password_also_reads_again_what_was_already_on_its_way() {
    let mut state = DatabaseState::default();
    state.open(W1, &schema_key("a"));
    let (before, _) = node_read(&mut state);
    let write = state.provide_password(W1, "a", DbSecrets::default()).unwrap();
    sent(&mut state);
    state.apply(DatabaseUpdate::Written { ticket: write, result: Ok(None) });
    assert!(sent(&mut state).is_empty(), "one read at a time");
    answer_node(&mut state, before, Err(refused("database.password_required")));
    assert!(matches!(node_read(&mut state).1, DbNodeRead::Objects { .. }));
}

#[test]
fn a_folder_shows_the_refresh_of_its_schema() {
    let mut state = DatabaseState::default();
    let folder =
        DbNodeKey::Folder { id: "a".to_owned(), database: "app".to_owned(), schema: "public".to_owned(), kind: Default::default() };
    state.refresh(W1, &folder);
    assert!(state.is_refreshing(W1, &folder) && state.is_refreshing(W1, &schema_key("a")));
}

#[test]
fn a_refresh_keeps_a_closed_node_whose_read_runs() {
    for reopened in [true, false] {
        let mut state = DatabaseState::default();
        state.open(W1, &schema_key("a"));
        let (before, _) = node_read(&mut state);
        state.close(W1, &schema_key("a"));
        state.refresh(W1, &database_key("a"));
        let refresh = only_ticket(&mut state);
        state.apply(DatabaseUpdate::Refreshed { ticket: refresh, result: Ok(()) });
        assert!(sent(&mut state).is_empty(), "the closed schema is not asked twice");
        if reopened {
            state.open(W1, &schema_key("a"));
            assert!(sent(&mut state).is_empty(), "its read still runs");
        }
        answer_node(&mut state, before, Ok(no_objects()));
        if reopened {
            assert!(matches!(node_read(&mut state).1, DbNodeRead::Objects { .. }));
        } else {
            assert!(sent(&mut state).is_empty() && state.node(W1, &schema_key("a")).is_none());
        }
    }
}
