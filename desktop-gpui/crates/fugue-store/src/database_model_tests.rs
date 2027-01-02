//! The rules on late answers, the locked vault and the lost host.

use fugue_hostlink::{DbListing, DbSave, DbScope, DbSecrets, DbSslMode, DbStep, DbStepStatus, DbTestResult, DbTestStep, SecretText};
use tokio::sync::oneshot::{self, error::TryRecvError};

use super::*;
use crate::database::DatabaseEvent;
use crate::database_test_support::*;

fn names(state: &DatabaseState, workspace_id: &str) -> Vec<String> {
    state.connections(workspace_id).map(|c| c.name.clone()).collect()
}

fn step() -> DbTestStep {
    DbTestStep { step: DbStep::Tcp, status: DbStepStatus::Ok, error_code: String::new(), tunnel_error_code: String::new() }
}

fn passed() -> Box<DbTestResult> {
    Box::new(DbTestResult { ok: true, failed: None, server_version: String::new(), server_message: String::new() })
}

/// A test under way, and the other end of its cancel.
fn testing(state: &mut DatabaseState, connection: DbConnection) -> (u64, oneshot::Receiver<()>) {
    let ticket = state.test(W1, connection, DbSecrets::default()).unwrap();
    match only(state) {
        DatabaseCommand::Test { stop, .. } => (ticket, stop),
        _ => panic!("expected a test"),
    }
}

#[test]
fn an_answer_lands_only_in_the_workspace_that_asked() {
    let mut state = DatabaseState::default();
    state.read_list(W1);
    let first = only_ticket(&mut state);
    state.read_list(W2);
    let second = only_ticket(&mut state);
    answer_list(&mut state, second, vec![conn("b")]);
    answer_list(&mut state, first, vec![conn("a")]);
    assert_eq!((names(&state, W1), names(&state, W2)), (vec!["name-a".to_owned()], vec!["name-b".to_owned()]));
}

#[test]
fn a_list_from_before_a_write_is_dropped() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.read_list(W1);
    let slow = only_ticket(&mut state);

    let write = state.duplicate(W1, "a").unwrap();
    sent(&mut state);
    state.apply(DatabaseUpdate::Written { ticket: write, result: Ok(Some(Box::new(conn("copy")))) });
    let fresh = only_ticket(&mut state);
    answer_list(&mut state, fresh, vec![conn("a"), conn("copy")]);
    answer_list(&mut state, slow, vec![conn("a")]);

    assert_eq!(names(&state, W1), ["name-a", "name-copy"]);
    let settled = DatabaseEvent::Settled { ticket: write, op: DbOp::Duplicate, result: Ok("copy".to_owned()), password_missing: false };
    assert_eq!(state.events, [settled]);
}

#[test]
fn what_was_asked_about_a_connection_before_it_changed_is_dropped() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.open(W1, &schema_key("a"));
    let (old_node, _) = node_read(&mut state);
    let (old_test, mut stop) = testing(&mut state, conn("a"));

    let moved = DbConnection { host: "other.internal".to_owned(), ..conn("a") };
    state.reread_lists();
    let ticket = only_ticket(&mut state);
    answer_list(&mut state, ticket, vec![moved]);

    let (new_node, _) = node_read(&mut state);
    assert_ne!(old_node, new_node);
    assert_eq!(stop.try_recv(), Err(TryRecvError::Closed), "the test is canceled");
    answer_node(&mut state, old_node, Ok(no_objects()));
    state.apply(DatabaseUpdate::TestDone { ticket: old_test, result: Ok(passed()) });
    assert_eq!(state.node_status(W1, &schema_key("a")), &DbStatus::Loading);
    assert!(state.test_run().is_none());
}

#[test]
fn a_deleted_connection_takes_no_late_answer() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    listed(&mut state, W2, vec![conn("a")]);
    state.open(W2, &schema_key("a"));
    let (node, _) = node_read(&mut state);
    state.read_connection(W1, "a");
    let get = only_ticket(&mut state);

    let write = state.delete(W1, "a").unwrap();
    sent(&mut state);
    state.apply(DatabaseUpdate::Written { ticket: write, result: Ok(None) });
    answer_node(&mut state, node, Ok(no_objects()));
    state.apply(DatabaseUpdate::Got { ticket: get, result: Ok(Box::new(conn("a"))) });

    assert!(names(&state, W1).is_empty() && names(&state, W2).is_empty());
    assert!(state.connection(W1, "a").unwrap().value().is_none());
    assert!(state.node(W2, &schema_key("a")).is_none() && !state.is_open(W2, &schema_key("a")));
    assert_eq!(sent(&mut state).len(), 2, "both lists are read again");
}

#[test]
fn a_vault_lock_keeps_only_names_and_drops_what_comes_late() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.read_connection(W1, "by-id-only");
    let get = only_ticket(&mut state);
    state.open(W1, &schema_key("a"));
    let (node, _) = node_read(&mut state);
    state.refresh(W1, &connection_key("a"));
    let refresh = only_ticket(&mut state);
    state.read_list(W1);
    let list = only_ticket(&mut state);
    let (test, mut stop) = testing(&mut state, conn("a"));
    let url = state.parse_url(SecretText::new("postgres://u:p@h/d".to_owned())).unwrap();
    sent(&mut state);

    state.set_vault_locked(true);
    let names_read = only_ticket(&mut state);
    let kept = state.connection(W1, "a").unwrap().value().unwrap();
    assert_eq!((kept.name.as_str(), kept.host.as_str(), kept.user.as_str()), ("name-a", "", ""));
    assert!(state.connection(W1, "by-id-only").is_none() && state.is_withheld(W1));
    assert!(state.node(W1, &schema_key("a")).is_none() && state.test_run().is_none());
    assert!(!state.is_refreshing(W1, &connection_key("a")));
    assert_eq!(stop.try_recv(), Err(TryRecvError::Closed));
    let locked = DatabaseEvent::UrlRead { ticket: url, result: Err(failure("locked", DbOp::ParseUrl)) };
    assert_eq!(state.events, [locked]);
    state.events.clear();

    state.apply(DatabaseUpdate::Got { ticket: get, result: Ok(Box::new(conn("by-id-only"))) });
    answer_node(&mut state, node, Ok(no_objects()));
    state.apply(DatabaseUpdate::Refreshed { ticket: refresh, result: Ok(()) });
    answer_list(&mut state, list, vec![conn("a")]);
    state.apply(DatabaseUpdate::TestStep { ticket: test, step: step() });
    state.apply(DatabaseUpdate::UrlParsed { ticket: url, result: Err(refused("internal")) });
    assert_eq!(state.connection(W1, "a").unwrap().value().unwrap().host, "");
    assert!(state.node(W1, &schema_key("a")).is_none() && state.test_run().is_none() && state.events.is_empty());
    assert!(sent(&mut state).is_empty());

    // Even details in the answer of the names are not kept.
    answer_list(&mut state, names_read, vec![conn("a")]);
    assert_eq!(state.connection(W1, "a").unwrap().value().unwrap().host, "");

    state.set_vault_locked(false);
    assert!(state.is_withheld(W1), "the answer with details came while locked and was stripped");
    let again = only_ticket(&mut state);
    answer_list(&mut state, again, vec![conn("a")]);
    assert!(!state.is_withheld(W1));
    assert_eq!(state.connection(W1, "a").unwrap().value().unwrap().host, "db.internal");
}

#[test]
fn nothing_but_names_is_asked_behind_a_locked_vault() {
    let mut state = DatabaseState::default();
    state.set_vault_locked(true);
    state.read_connection(W1, "a");
    state.open(W1, &schema_key("a"));
    state.refresh(W1, &schema_key("a"));
    assert!(sent(&mut state).is_empty());
    let locked = |op| Err(failure("locked", op));
    assert_eq!(state.save(W1, DbSave { connection: conn("a"), ..DbSave::default() }), locked(DbOp::Save));
    assert_eq!(state.delete(W1, "a"), locked(DbOp::Delete));
    assert_eq!(state.test(W1, conn("a"), DbSecrets::default()), locked(DbOp::Test));
    assert_eq!(state.parse_url(SecretText::new("u".to_owned())), locked(DbOp::ParseUrl));
    assert!(sent(&mut state).is_empty());
    state.read_list(W1);
    assert_eq!(sent(&mut state).len(), 1);
}

#[test]
fn a_list_of_names_drops_the_tree_without_waiting_for_the_vault() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.open(W1, &schema_key("a"));
    let (node, _) = node_read(&mut state);
    answer_node(&mut state, node, Ok(no_objects()));
    state.read_connection(W1, "by-id-only");
    let get = only_ticket(&mut state);
    state.apply(DatabaseUpdate::Got { ticket: get, result: Ok(Box::new(conn("by-id-only"))) });
    state.reread_lists();
    let ticket = only_ticket(&mut state);
    let names = DbConnection { id: "a".to_owned(), name: "name-a".to_owned(), ..DbConnection::default() };
    let listing = DbListing { connections: vec![names], details_withheld: true };
    state.apply(DatabaseUpdate::Listed { ticket, result: Ok(listing) });

    assert!(state.is_withheld(W1) && state.node(W1, &schema_key("a")).is_none());
    assert!(state.connection(W1, "by-id-only").is_none());
    assert_eq!(state.connection(W1, "a").unwrap().value().unwrap().host, "");
}

#[test]
fn a_lost_host_leaves_nothing_loading() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.read_list(W1);
    state.read_connection(W1, "b");
    state.open(W1, &schema_key("a"));
    // Waits for the read of "b".
    state.open(W1, &connection_key("b"));
    state.refresh(W1, &schema_key("a"));
    let commands = sent(&mut state);
    let write = state.delete(W1, "a").unwrap();
    let (_, mut stop) = testing_after(&mut state);
    let url = state.parse_url(SecretText::new("u".to_owned())).unwrap();
    sent(&mut state);

    state.disconnected();
    assert!(matches!(state.list_status(W1), DbStatus::Failed(_)));
    assert!(matches!(state.connection(W1, "b").unwrap().status(), DbStatus::Failed(_)));
    for key in [schema_key("a"), connection_key("b")] {
        assert!(matches!(state.node_status(W1, &key), DbStatus::Failed(_)), "{key:?}");
    }
    assert!(!state.is_refreshing(W1, &schema_key("a")) && state.busy().is_none() && !state.is_parsing(url));
    assert!(matches!(state.test_run().unwrap().status(), DbStatus::Failed(_)));
    assert_eq!(stop.try_recv(), Err(TryRecvError::Closed));
    let gone = DatabaseEvent::Settled {
        ticket: write,
        op: DbOp::Delete,
        result: Err(failure("unavailable", DbOp::Delete)),
        password_missing: false,
    };
    assert_eq!(state.events[0], gone);
    assert_eq!(state.events.len(), 2);

    // The answers that were on the way find nobody.
    for command in &commands {
        if let DatabaseCommand::Node { ticket, .. } = command {
            answer_node(&mut state, *ticket, Ok(no_objects()));
        }
    }
    assert!(matches!(state.node_status(W1, &schema_key("a")), DbStatus::Failed(_)));
    state.reread_lists();
    assert!(matches!(only(&mut state), DatabaseCommand::List { .. }));
}

/// A test started while other commands are already queued.
fn testing_after(state: &mut DatabaseState) -> (u64, oneshot::Receiver<()>) {
    sent(state);
    testing(state, conn("a"))
}

#[test]
fn one_write_at_a_time_and_a_failed_one_still_reads_the_lists_again() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    let write = state.save(W1, DbSave { connection: conn("a"), ..DbSave::default() }).unwrap();
    assert_eq!(state.delete(W1, "a"), Err(failure("busy", DbOp::Delete)));
    sent(&mut state);
    // Not the answer of this write.
    state.apply(DatabaseUpdate::Written { ticket: write + 1, result: Ok(None) });
    assert!(state.busy().is_some() && state.events.is_empty());
    state.apply(DatabaseUpdate::Written { ticket: write, result: Err(refused("database.name_taken")) });
    assert!(state.busy().is_none());
    assert!(matches!(only(&mut state), DatabaseCommand::List { .. }));
}

#[test]
fn a_saved_connection_is_placed_by_its_scope_and_an_unknown_setting_is_not_sent() {
    let mut state = DatabaseState::default();
    let mine = DbConnection { scope: DbScope::Workspace, workspace_id: "elsewhere".to_owned(), ..conn("a") };
    state.save(W1, DbSave { connection: mine, ..DbSave::default() }).unwrap();
    match only(&mut state) {
        DatabaseCommand::Save { save, .. } => assert_eq!(save.connection.workspace_id, W1),
        _ => panic!("expected a save"),
    }
    state.disconnected();
    let unknown = DbConnection { ssl_mode: DbSslMode::Unknown, ..conn("a") };
    assert_eq!(state.save(W1, DbSave { connection: unknown.clone(), ..DbSave::default() }), Err(failure("unknown_setting", DbOp::Save)));
    assert_eq!(state.test(W1, unknown, DbSecrets::default()), Err(failure("unknown_setting", DbOp::Test)));
    assert!(sent(&mut state).is_empty());
}

#[test]
fn one_test_at_a_time_takes_only_its_own_steps() {
    let mut state = DatabaseState::default();
    let (old, mut old_stop) = testing(&mut state, conn(""));
    let (new, mut new_stop) = testing(&mut state, conn(""));
    assert_eq!(old_stop.try_recv(), Err(TryRecvError::Closed), "the new test cancels the old one");
    state.apply(DatabaseUpdate::TestStep { ticket: old, step: step() });
    state.apply(DatabaseUpdate::TestDone { ticket: old, result: Ok(passed()) });
    assert_eq!(state.test_run().unwrap().status(), &DbStatus::Loading);
    assert!(state.test_run().unwrap().steps().is_empty());

    state.apply(DatabaseUpdate::TestStep { ticket: new, step: step() });
    let failed = DbTestStep { step: DbStep::Auth, status: DbStepStatus::Failed, error_code: "database.auth_failed".to_owned(), ..step() };
    let result = Box::new(DbTestResult { ok: false, failed: Some(failed), ..*passed() });
    state.apply(DatabaseUpdate::TestDone { ticket: new, result: Ok(result) });
    let run = state.test_run().unwrap();
    assert_eq!((run.steps().len(), run.result().map(|r| r.ok)), (2, Some(false)));

    assert_eq!(new_stop.try_recv(), Err(TryRecvError::Closed));
    let (ticket, mut third) = testing(&mut state, conn(""));
    // The ticket of an older run ends nothing.
    assert!(!state.cancel_test(new));
    assert_eq!(third.try_recv(), Err(TryRecvError::Empty));
    assert!(state.cancel_test(ticket) && state.test_run().is_none());
    assert_eq!(third.try_recv(), Err(TryRecvError::Closed));
}

#[test]
fn a_list_read_is_quiet_only_while_it_is_a_requests_own() {
    let read = |state: &mut DatabaseState, quiet: bool| {
        state.quiet = quiet;
        state.read_list(W1);
        state.quiet = false;
    };
    // Who started the read, who joined it, whether the host was lost, and whether what was unfolded folds.
    let cases =
        [(true, None, false, true), (true, Some(false), false, false), (false, Some(true), false, false), (true, None, true, false)];
    for (case, (starts, joins, cut, folds)) in cases.into_iter().enumerate() {
        let mut state = DatabaseState::default();
        listed(&mut state, W1, vec![conn("a")]);
        state.open(W1, &schema_key("a"));
        let (node, _) = node_read(&mut state);
        answer_node(&mut state, node, Ok(no_objects()));
        read(&mut state, starts);
        let mut ticket = only_ticket(&mut state);
        if let Some(quiet) = joins {
            read(&mut state, quiet);
        }
        if cut {
            assert!(state.disconnected());
            state.reconnected();
            ticket = only_ticket(&mut state);
        }
        answer_list(&mut state, ticket, vec![DbConnection { host: "other.internal".to_owned(), ..conn("a") }]);
        assert_eq!(sent(&mut state).is_empty(), folds, "case {case}");
    }
}
