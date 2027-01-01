//! What a pasted password leaves behind, when the views are told to ask again, and what is kept and for how long.

use fugue_hostlink::{DbAuth, DbListing, DbSave, DbSaveMode, DbScope, DbSecrets, SecretText};

use super::*;
use crate::database::DatabaseEvent;
use crate::database_test_support::*;

/// A save that brings the handle of a pasted URL, answered with a record that holds a password or not.
fn saved(save: impl FnOnce(&mut DbSave), has_password: bool) -> bool {
    let mut state = DatabaseState::default();
    let mut given = DbSave { connection: conn(""), ..DbSave::default() };
    given.secrets.pending_id = "p1".to_owned();
    save(&mut given);
    let ticket = state.save(W1, given).unwrap();
    let record = DbConnection { has_password, ..conn("new") };
    state.apply(DatabaseUpdate::Written { ticket, result: Ok(Some(Box::new(record))) });
    match state.events.as_slice() {
        [DatabaseEvent::Settled { result: Ok(_), password_missing, .. }] => *password_missing,
        _ => panic!("expected the end of one save"),
    }
}

#[test]
fn a_save_says_when_the_password_of_the_pasted_url_did_not_come() {
    assert!(saved(|_| {}, false));
    assert!(saved(|s| s.secrets.password = Some(SecretText::new(String::new())), false), "an empty field is no password");
    assert!(saved(|s| s.connection.save_mode = DbSaveMode::UntilRestart, false));
    assert!(!saved(|_| {}, true));
    assert!(!saved(|s| s.secrets.pending_id.clear(), false), "no URL was pasted");
    assert!(!saved(|s| s.secrets.password = Some(SecretText::new("typed".to_owned())), false));
    assert!(!saved(|s| s.clear_password = true, false));
    assert!(!saved(|s| s.connection.save_mode = DbSaveMode::Never, false));
    assert!(!saved(|s| s.connection.auth = DbAuth::NoAuth, false));
}

#[test]
fn the_views_are_told_to_ask_again_when_the_vault_opens_and_when_the_host_is_back() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.set_vault_locked(true);
    assert!(state.events.is_empty());
    state.set_vault_locked(false);
    assert_eq!(std::mem::take(&mut state.events), [DatabaseEvent::Available]);

    sent(&mut state);
    state.disconnected();
    assert!(state.events.is_empty());
    state.reconnected();
    assert_eq!(std::mem::take(&mut state.events), [DatabaseEvent::Available]);
    assert!(matches!(only(&mut state), DatabaseCommand::List { .. }), "the list is read again by the store");
}

#[test]
fn a_lock_known_only_from_a_list_ends_when_the_vault_says_open() {
    let mut state = DatabaseState::default();
    state.read_list(W1);
    let ticket = only_ticket(&mut state);
    // As the host's summary decodes: an absent `warn_before_prod_writes` is on.
    let summary = DbConnection {
        id: "a".to_owned(),
        name: "name-a".to_owned(),
        scope: DbScope::Global,
        warn_before_prod_writes: true,
        ..DbConnection::default()
    };
    state.apply(DatabaseUpdate::Listed { ticket, result: Ok(DbListing { connections: vec![summary], details_withheld: true }) });
    assert!(state.is_withheld(W1));

    assert!(state.set_vault_locked(false));
    assert_eq!(std::mem::take(&mut state.events), [DatabaseEvent::Available]);
    let list = only_ticket(&mut state);
    assert!(state.is_withheld(W1), "until the details are here");
    assert!(!state.set_vault_locked(false), "the list is being read");
    assert!(state.events.is_empty() && sent(&mut state).is_empty());

    // A read that fails is tried again at the next news of the vault.
    state.apply(DatabaseUpdate::Listed { ticket: list, result: Err(refused("unavailable")) });
    assert!(state.is_withheld(W1));
    assert!(state.set_vault_locked(false));
    let list = only_ticket(&mut state);
    let test = state.test(W1, conn("a"), DbSecrets::default()).unwrap();
    sent(&mut state);
    answer_list(&mut state, list, vec![conn("a")]);
    assert!(!state.is_withheld(W1));
    assert_eq!(state.test_run().map(|run| run.ticket()), Some(test), "names that become a record are not a change");
    state.events.clear();
    assert!(!state.set_vault_locked(false));
}

#[test]
fn the_names_kept_over_a_lock_are_not_a_change() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.set_vault_locked(true);
    sent(&mut state);
    state.set_vault_locked(false);
    assert!(state.is_withheld(W1), "until the details are here");
    let list = only_ticket(&mut state);
    let test = state.test(W1, conn("a"), DbSecrets::default()).unwrap();
    state.open(W1, &schema_key("a"));
    sent(&mut state);

    answer_list(&mut state, list, vec![conn("a")]);
    assert_eq!(state.test_run().map(|run| run.ticket()), Some(test));
    assert!(sent(&mut state).is_empty(), "the node is not read twice");
}

#[test]
fn the_workspace_asked_for_longest_ago_makes_room() {
    let mut state = DatabaseState::default();
    for n in 1..=MAX_WORKSPACES {
        listed(&mut state, &format!("ws{n}"), vec![conn("a")]);
    }
    // Asked again, so the second one is now the oldest.
    state.read_list("ws1");
    sent(&mut state);
    state.open("ws2", &schema_key("a"));
    state.refresh("ws2", &schema_key("a"));
    sent(&mut state);
    for n in (3..=MAX_WORKSPACES).chain([1]) {
        state.read_connection(&format!("ws{n}"), "a");
    }
    sent(&mut state);

    state.read_list("new");
    assert_eq!(state.list_status("ws2"), &DbStatus::NotRead);
    assert!(state.node("ws2", &schema_key("a")).is_none() && !state.is_refreshing("ws2", &schema_key("a")));
    for kept in ["ws1", "ws3", "new"] {
        assert_ne!(state.list_status(kept), &DbStatus::NotRead, "{kept}");
    }
}

#[test]
fn what_changes_nothing_says_so() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    assert!(!state.disconnected(), "nothing was waited for");
    assert!(!state.set_vault_locked(false));
    assert!(state.set_vault_locked(true));
    assert!(!state.set_vault_locked(true));
    let late = [
        DatabaseUpdate::Listed { ticket: 999, result: Err(refused("internal")) },
        DatabaseUpdate::Got { ticket: 999, result: Err(refused("internal")) },
        DatabaseUpdate::Node { ticket: 999, result: Ok(no_objects()) },
        DatabaseUpdate::Refreshed { ticket: 999, result: Ok(()) },
        DatabaseUpdate::Written { ticket: 999, result: Ok(None) },
        DatabaseUpdate::UrlParsed { ticket: 999, result: Err(refused("internal")) },
        DatabaseUpdate::TestDone { ticket: 999, result: Err(refused("internal")) },
    ];
    for update in late {
        assert!(!state.apply(update));
    }
}

#[test]
fn a_save_over_a_record_of_names_reads_the_tree_again() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.set_vault_locked(true);
    state.set_vault_locked(false);
    // The list is not back yet: what is known of "a" is its name.
    state.open(W1, &schema_key("a"));
    sent(&mut state);
    let save = state.save(W1, DbSave { connection: conn("a"), ..DbSave::default() }).unwrap();
    sent(&mut state);
    state.apply(DatabaseUpdate::Written { ticket: save, result: Ok(Some(Box::new(conn("a")))) });
    assert!(sent(&mut state).iter().any(|c| matches!(c, DatabaseCommand::Node { .. })), "read with the old settings");
}

/// A list of a locked host with no connections.
fn answer_withheld(state: &mut DatabaseState, ticket: u64) {
    state.apply(DatabaseUpdate::Listed { ticket, result: Ok(DbListing { connections: Vec::new(), details_withheld: true }) });
}

#[test]
fn a_list_still_on_its_way_when_the_vault_opens_is_asked_once_more_if_withheld() {
    let mut state = DatabaseState::default();
    state.read_list(W1);
    let first = only_ticket(&mut state);
    assert!(!state.set_vault_locked(false), "nothing to show for it yet");
    answer_withheld(&mut state, first);
    let second = only_ticket(&mut state);
    assert_eq!(std::mem::take(&mut state.events), [DatabaseEvent::Available]);
    // Once: the next withheld answer waits for news of the vault.
    answer_withheld(&mut state, second);
    assert!(sent(&mut state).is_empty() && state.events.is_empty());
}

#[test]
fn one_withheld_list_drops_the_details_of_every_workspace() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    listed(&mut state, W2, vec![conn("b")]);
    state.open(W2, &schema_key("b"));
    sent(&mut state);
    state.reread_lists();
    let commands = sent(&mut state);
    let first = commands.iter().find(|c| matches!(c, DatabaseCommand::List { workspace_id, .. } if workspace_id == W1)).unwrap();
    answer_withheld(&mut state, ticket(first));
    // The list of W2 may have been answered before the lock: it is asked again.
    assert!(matches!(only(&mut state), DatabaseCommand::List { workspace_id, .. } if workspace_id == W2));

    assert!(state.is_withheld(W2) && state.node(W2, &schema_key("b")).is_none());
    assert_eq!(state.connection(W2, "b").unwrap().value().unwrap().host, "");
    // The list of W2 is still on its way; the one of W1 is read again.
    assert!(state.set_vault_locked(false));
    assert!(matches!(only(&mut state), DatabaseCommand::List { workspace_id, .. } if workspace_id == W1));
}

#[test]
fn a_list_older_than_the_read_of_one_connection_does_not_undo_it() {
    let moved = || DbConnection { host: "other.internal".to_owned(), ..conn("a") };
    for answered_first in [false, true] {
        let mut state = DatabaseState::default();
        listed(&mut state, W1, vec![conn("a")]);
        state.read_list(W1);
        let list = only_ticket(&mut state);
        state.read_connection(W1, "a");
        let get = only_ticket(&mut state);
        let got = DatabaseUpdate::Got { ticket: get, result: Ok(Box::new(moved())) };
        if answered_first {
            state.apply(got);
            answer_list(&mut state, list, vec![conn("a")]);
        } else {
            answer_list(&mut state, list, vec![conn("a")]);
            assert_eq!(state.connection(W1, "a").unwrap().status(), &DbStatus::Loading);
            state.apply(got);
        }
        assert_eq!(state.connection(W1, "a").unwrap().value().unwrap().host, "other.internal", "{answered_first}");
    }
}

const W3: &str = "w3";

/// Three lists on their way: their tickets, by workspace.
fn three_loading(state: &mut DatabaseState) -> [u64; 3] {
    [W1, W2, W3].map(|workspace_id| {
        state.read_list(workspace_id);
        only_ticket(state)
    })
}

/// The lists asked in `commands`, in the order of their sending.
fn asked_lists(commands: Vec<DatabaseCommand>) -> Vec<(String, u64)> {
    let lists = commands.into_iter().filter_map(|c| match c {
        DatabaseCommand::List { ticket, workspace_id } => Some((workspace_id, ticket)),
        _ => None,
    });
    let mut lists: Vec<(String, u64)> = lists.collect();
    lists.sort_by_key(|(_, ticket)| *ticket);
    lists
}

#[test]
fn a_full_list_from_before_a_lock_does_not_bring_details_back() {
    let mut state = DatabaseState::default();
    let [first, second, _] = three_loading(&mut state);
    answer_withheld(&mut state, first);
    answer_list(&mut state, second, vec![conn("b")]);
    assert!(state.is_withheld(W2) && state.connection(W2, "b").is_none());
    assert_eq!(state.list_status(W2), &DbStatus::Loading);
}

#[test]
fn withheld_answers_ask_only_for_what_is_on_its_way_and_the_unlock_gets_every_detail() {
    // Without and with news of the vault while the three are read.
    for (told_open, reads) in [(false, 3), (true, 6)] {
        let mut state = DatabaseState::default();
        let first = three_loading(&mut state);
        if told_open {
            assert!(!state.set_vault_locked(false));
        }
        let mut waiting: Vec<(String, u64)> = [W1, W2, W3].into_iter().map(str::to_owned).zip(first).collect();
        let (mut asked, mut answered) = (0, 0);
        while !waiting.is_empty() {
            let (_, ticket) = waiting.remove(0);
            answer_withheld(&mut state, ticket);
            let again = asked_lists(sent(&mut state));
            asked += again.len();
            waiting.extend(again);
            answered += 1;
            assert!(answered < 32, "the reads do not end");
        }
        assert_eq!(asked, reads, "{told_open}");
        assert!([W1, W2, W3].iter().all(|w| state.is_withheld(w) && state.list_status(w) == &DbStatus::Loaded));

        assert!(state.set_vault_locked(false));
        for (workspace_id, ticket) in asked_lists(sent(&mut state)) {
            answer_list(&mut state, ticket, vec![conn(&workspace_id)]);
        }
        for workspace_id in [W1, W2, W3] {
            assert!(!state.is_withheld(workspace_id), "{workspace_id}");
            assert_eq!(state.connection(workspace_id, workspace_id).unwrap().value().unwrap().host, "db.internal");
        }
    }
}

#[test]
fn a_withheld_list_told_again_asks_again_for_every_list_it_emptied() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.read_list(W2);
    let second = only_ticket(&mut state);
    assert!(!state.set_vault_locked(false), "nothing is withheld yet");
    answer_withheld(&mut state, second);
    let again = asked_lists(sent(&mut state));
    let mut asked: Vec<&str> = again.iter().map(|(workspace_id, _)| workspace_id.as_str()).collect();
    asked.sort_unstable();
    assert_eq!(asked, [W1, W2], "the loaded one lost its details too");
    for (workspace_id, ticket) in again {
        answer_list(&mut state, ticket, vec![conn("a")]);
        assert!(state.detailed(&workspace_id, "a").is_some(), "{workspace_id}");
    }
}

#[test]
fn a_save_answered_after_a_withheld_list_brings_no_details_back() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a")]);
    state.open(W1, &schema_key("a"));
    let save = state.save(W1, DbSave { connection: conn("a"), ..DbSave::default() }).unwrap();
    sent(&mut state);
    state.read_list(W1);
    let list = only_ticket(&mut state);
    let names = DbConnection { id: "a".to_owned(), name: "name-a".to_owned(), scope: DbScope::Global, ..DbConnection::default() };
    state.apply(DatabaseUpdate::Listed { ticket: list, result: Ok(DbListing { connections: vec![names], details_withheld: true }) });
    // Answered by the host before it locked, and told here after.
    state.apply(DatabaseUpdate::Written { ticket: save, result: Ok(Some(Box::new(conn("a")))) });
    assert!(state.detailed(W1, "a").is_none());
    assert_eq!(state.connection(W1, "a").unwrap().value().unwrap().host, "");
}

#[test]
fn a_connection_found_deleted_by_a_locked_list_stays_deleted_after_the_unlock() {
    let mut state = DatabaseState::default();
    listed(&mut state, W1, vec![conn("a"), conn("b")]);
    assert!(state.set_vault_locked(true));
    let locked = only_ticket(&mut state);
    let names = DbConnection { id: "b".to_owned(), name: "name-b".to_owned(), scope: DbScope::Global, ..DbConnection::default() };
    state.apply(DatabaseUpdate::Listed { ticket: locked, result: Ok(DbListing { connections: vec![names], details_withheld: true }) });
    assert!(state.set_vault_locked(false));
    let open = only_ticket(&mut state);
    answer_list(&mut state, open, vec![conn("b")]);
    let gone = state.connection(W1, "a").unwrap();
    assert!(gone.value().is_none());
    assert_eq!(gone.status(), &DbStatus::Failed(failure("database.not_found", DbOp::Read)));
}
