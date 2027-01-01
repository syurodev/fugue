//! The form's own reads (FUG-530): apart from the tree, dropped by a lock and by a change of the connection.

use fugue_hostlink::{DatabaseCommand, DatabaseUpdate, DbIdent, DbNodeContent, DbNodeRead, DbSshChoice};

use super::*;
use crate::database_model::DbWithheld;
use crate::database_read::DbStatus;
use crate::database_test_support::*;

fn one_database() -> DbNodeContent {
    DbNodeContent::Databases(vec![DbIdent::of("app".to_owned())])
}

/// A state with all three reads answered for connection `a`.
fn read() -> DatabaseState {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    assert!(state.read_ssh_choices(W1));
    let ticket = only_ticket(&mut state);
    let choice = DbSshChoice { id: "s1".to_owned(), ..DbSshChoice::default() };
    assert!(state.apply(DatabaseUpdate::SshChoices { ticket, result: Ok(vec![choice]) }));
    assert!(state.read_databases(W1, "a"));
    let (ticket, _) = node_read(&mut state);
    assert!(state.apply(DatabaseUpdate::Node { ticket, result: Ok(one_database()) }));
    assert!(state.read_all_schemas(W1, "a", "app"));
    let (ticket, _) = node_read(&mut state);
    assert!(state.apply(DatabaseUpdate::Node { ticket, result: Ok(no_objects()) }));
    state
}

#[test]
fn the_forms_schemas_are_asked_for_without_the_filter_and_are_not_a_node_of_the_tree() {
    let mut state = DatabaseState::default();
    assert!(state.read_all_schemas(W1, "a", "app"));
    let (ticket, asked) = node_read(&mut state);
    assert_eq!(asked, DbNodeRead::AllSchemas { id: "a".to_owned(), database: "app".to_owned() });
    // Asked again while it is read: nothing is sent twice.
    assert!(!state.read_all_schemas(W1, "a", "app"));
    assert!(sent(&mut state).is_empty());
    assert!(state.apply(DatabaseUpdate::Node { ticket, result: Ok(no_objects()) }));
    assert_eq!(state.all_schemas(W1, "a", "app").map(DbRead::status), Some(&DbStatus::Loaded));
    assert!(state.workspaces[W1].nodes.is_empty(), "the tree holds nothing of it");
}

#[test]
fn a_late_answer_is_dropped_and_a_failed_read_says_why() {
    let mut state = DatabaseState::default();
    assert!(state.read_databases(W1, "a"));
    let (ticket, _) = node_read(&mut state);
    assert!(!state.apply(DatabaseUpdate::Node { ticket: ticket + 1, result: Ok(one_database()) }));
    assert!(state.apply(DatabaseUpdate::Node { ticket, result: Err(refused("database.password_required")) }));
    assert!(matches!(state.databases_of(W1, "a").map(DbRead::status), Some(DbStatus::Failed(_))));
}

#[test]
fn a_lock_drops_what_the_form_read_and_asks_for_nothing_more() {
    let mut state = read();
    assert!(state.set_vault_locked(true));
    assert!(state.databases_of(W1, "a").is_none() && state.all_schemas(W1, "a", "app").is_none());
    assert_eq!(state.ssh_choices(W1).and_then(DbRead::value), None);
    sent(&mut state);
    assert!(!state.read_ssh_choices(W1) && !state.read_databases(W1, "a") && !state.read_all_schemas(W1, "a", "app"));
    assert!(sent(&mut state).is_empty());
}

#[test]
fn a_connection_that_changes_or_goes_takes_its_reads_and_leaves_the_ssh_list() {
    for change in [|s: &mut DatabaseState| s.changed(W1, "a"), |s: &mut DatabaseState| s.forget(W1, "a")] {
        let mut state = read();
        change(&mut state);
        assert!(state.databases_of(W1, "a").is_none() && state.all_schemas(W1, "a", "app").is_none());
        assert_eq!(state.ssh_choices(W1).and_then(DbRead::value).map(Vec::len), Some(1));
    }
}

#[test]
fn a_lost_host_ends_the_reads_that_wait() {
    let mut state = DatabaseState::default();
    state.read_ssh_choices(W1);
    state.read_databases(W1, "a");
    let commands = sent(&mut state);
    assert!(matches!(commands[0], DatabaseCommand::SshChoices { .. }));
    assert!(state.disconnected());
    assert!(matches!(state.ssh_choices(W1).map(DbRead::status), Some(DbStatus::Failed(_))));
    assert!(matches!(state.databases_of(W1, "a").map(DbRead::status), Some(DbStatus::Failed(_))));
}

#[test]
fn only_a_not_found_says_that_a_connection_is_deleted() {
    for (code, deleted) in [("unavailable", false), ("database.not_found", true), ("not_found", true)] {
        let mut state = DatabaseState::default();
        state.read_connection(W1, "z");
        let ticket = only_ticket(&mut state);
        state.apply(DatabaseUpdate::Got { ticket, result: Err(refused(code)) });
        assert_eq!(state.is_deleted(W1, "z"), deleted, "{code}");
    }
    assert!(!read().is_deleted(W1, "a") && !DatabaseState::default().is_deleted(W1, "a"));
}

#[test]
fn a_record_read_as_not_found_is_forgotten_and_any_other_failure_keeps_it() {
    for (code, kept) in [("unavailable", true), ("database.not_found", false), ("not_found", false)] {
        let mut state = read();
        state.read_connection(W1, "a");
        let ticket = only_ticket(&mut state);
        state.apply(DatabaseUpdate::Got { ticket, result: Err(refused(code)) });
        assert_eq!(state.is_deleted(W1, "a"), !kept, "{code}");
        assert_eq!(state.detailed(W1, "a").is_some(), kept, "{code}");
        assert_eq!(state.connections(W1).any(|c| c.id == "a"), kept, "{code}");
    }
}

#[test]
fn only_a_lock_is_called_a_lock() {
    let mut state = read();
    assert_eq!(state.withheld(W1), None);
    state.set_vault_locked(true);
    assert_eq!(state.withheld(W1), Some(DbWithheld::Locked));
    sent(&mut state);
    state.set_vault_locked(false);
    assert_eq!(state.withheld(W1), Some(DbWithheld::Loading));
    let ticket = only_ticket(&mut state);
    state.apply(DatabaseUpdate::Listed { ticket, result: Err(refused("unavailable")) });
    assert_eq!(state.withheld(W1), Some(DbWithheld::Missing));
    assert!(state.is_withheld(W1));
}
