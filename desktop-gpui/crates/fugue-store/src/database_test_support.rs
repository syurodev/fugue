//! What the Database tests share: a state to ask, the commands it sent and the answers of a host.

use fugue_hostlink::{
    DatabaseCommand, DatabaseUpdate, DbAuth, DbConnection, DbEngine, DbListing, DbNodeContent, DbNodeRead, DbSaveMode, DbScope, RpcFailure,
};

use crate::database_model::DatabaseState;
use crate::database_read::DbNodeKey;

pub(crate) const W1: &str = "w1";
pub(crate) const W2: &str = "w2";

pub(crate) fn conn(id: &str) -> DbConnection {
    DbConnection {
        id: id.to_owned(),
        name: format!("name-{id}"),
        engine: DbEngine::Postgres,
        host: "db.internal".to_owned(),
        user: "app".to_owned(),
        auth: DbAuth::UserPassword,
        save_mode: DbSaveMode::Forever,
        scope: DbScope::Global,
        ..DbConnection::default()
    }
}

pub(crate) fn refused(code: &str) -> RpcFailure {
    RpcFailure { code: code.to_owned() }
}

pub(crate) fn sent(state: &mut DatabaseState) -> Vec<DatabaseCommand> {
    std::mem::take(&mut state.commands)
}

pub(crate) fn ticket(command: &DatabaseCommand) -> u64 {
    use DatabaseCommand as C;
    match command {
        C::List { ticket, .. }
        | C::Get { ticket, .. }
        | C::Save { ticket, .. }
        | C::Delete { ticket, .. }
        | C::Duplicate { ticket, .. }
        | C::ParseUrl { ticket, .. }
        | C::ProvidePassword { ticket, .. }
        | C::Test { ticket, .. }
        | C::Node { ticket, .. }
        | C::SshChoices { ticket, .. }
        | C::Refresh { ticket, .. }
        | C::OpenSession { ticket, .. }
        | C::CloseSession { ticket, .. }
        | C::DescribeTable { ticket, .. }
        | C::BrowseTable { ticket, .. }
        | C::FetchPage { ticket, .. }
        | C::CountRows { ticket, .. }
        | C::CancelQuery { ticket, .. } => *ticket,
    }
}

/// The one command that was sent.
pub(crate) fn only(state: &mut DatabaseState) -> DatabaseCommand {
    let mut commands = sent(state);
    assert_eq!(commands.len(), 1, "expected one command");
    commands.remove(0)
}

pub(crate) fn only_ticket(state: &mut DatabaseState) -> u64 {
    ticket(&only(state))
}

/// The one node read that was sent.
pub(crate) fn node_read(state: &mut DatabaseState) -> (u64, DbNodeRead) {
    match only(state) {
        DatabaseCommand::Node { ticket, read, .. } => (ticket, read),
        _ => panic!("expected a node read"),
    }
}

pub(crate) fn answer_list(state: &mut DatabaseState, ticket: u64, connections: Vec<DbConnection>) {
    state.apply(DatabaseUpdate::Listed { ticket, result: Ok(DbListing { connections, details_withheld: false }) });
}

/// Reads the list of a workspace and answers it.
pub(crate) fn listed(state: &mut DatabaseState, workspace_id: &str, connections: Vec<DbConnection>) {
    state.read_list(workspace_id);
    let ticket = only_ticket(state);
    answer_list(state, ticket, connections);
    sent(state);
}

pub(crate) fn answer_node(state: &mut DatabaseState, ticket: u64, result: Result<DbNodeContent, RpcFailure>) {
    state.apply(DatabaseUpdate::Node { ticket, result });
}

pub(crate) fn schema_key(id: &str) -> DbNodeKey {
    DbNodeKey::Schema { id: id.to_owned(), database: "app".to_owned(), schema: "public".to_owned() }
}

pub(crate) fn connection_key(id: &str) -> DbNodeKey {
    DbNodeKey::Connection { id: id.to_owned() }
}

pub(crate) fn no_objects() -> DbNodeContent {
    DbNodeContent::Objects { objects: Vec::new(), warnings: Vec::new() }
}
