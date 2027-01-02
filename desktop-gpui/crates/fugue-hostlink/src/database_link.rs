//! The Database side of the link thread (FUG-528), in the shape of `accounts_link.rs`: one command enum, one
//! update enum and `dispatch`. There is no `follow_topics`: the host has no topic for connections, so the
//! store reads again itself.
//!
//! What to keep: every command carries the store's `ticket` and its answer gives it back. The store drops an
//! answer whose ticket it no longer waits for, so no answer names anything else.

use tokio::sync::oneshot;

use super::accounts::RpcFailure;
use super::client::HostClient;
use super::database::{DbConnection, DbListing, DbParsedUrl, DbSshChoice};
use super::database_calls::{DbNodeRead, DbSave, DbSecrets};
use super::database_catalog::{DbNodeContent, DbTestResult, DbTestStep};
use super::database_schema::DbTableDescription;
use super::database_table::{DbBrowseRequest, DbBrowseResponse, DbCountResult, DbResult};
use super::error::LinkError;
use super::vault::SecretText;
use super::worker::Updates;
use super::Update;

pub enum DatabaseCommand {
    List {
        ticket: u64,
        workspace_id: String,
    },
    Get {
        ticket: u64,
        workspace_id: String,
        id: String,
    },
    Save {
        ticket: u64,
        save: Box<DbSave>,
    },
    Delete {
        ticket: u64,
        workspace_id: String,
        id: String,
    },
    Duplicate {
        ticket: u64,
        workspace_id: String,
        id: String,
    },
    ParseUrl {
        ticket: u64,
        url: SecretText,
    },
    ProvidePassword {
        ticket: u64,
        workspace_id: String,
        id: String,
        secrets: DbSecrets,
    },
    /// The test runs until `stop` resolves: the store holds the sender and drops it to cancel.
    Test {
        ticket: u64,
        workspace_id: String,
        connection: Box<DbConnection>,
        secrets: DbSecrets,
        stop: oneshot::Receiver<()>,
    },
    Node {
        ticket: u64,
        workspace_id: String,
        read: DbNodeRead,
    },
    SshChoices {
        ticket: u64,
        workspace_id: String,
    },
    Refresh {
        ticket: u64,
        workspace_id: String,
        id: String,
        database: String,
        schema: String,
    },
    OpenSession {
        ticket: u64,
        workspace_id: String,
        connection_id: String,
        database: String,
    },
    CloseSession {
        ticket: u64,
        workspace_id: String,
        session_id: String,
    },
    DescribeTable {
        ticket: u64,
        workspace_id: String,
        id: String,
        database: String,
        schema: String,
        table: String,
    },
    BrowseTable {
        ticket: u64,
        workspace_id: String,
        request: Box<DbBrowseRequest>,
    },
    FetchPage {
        ticket: u64,
        workspace_id: String,
        session_id: String,
        query_id: String,
        page_rows: u32,
    },
    /// Runs until `stop` resolves: dropping the sender cancels the count on the host.
    CountRows {
        ticket: u64,
        workspace_id: String,
        session_id: String,
        schema: String,
        table: String,
        filter: String,
        stop: oneshot::Receiver<()>,
    },
    CancelQuery {
        ticket: u64,
        workspace_id: String,
        session_id: String,
    },
}

/// The answers. No `Debug`: nothing of them is for a log.
pub enum DatabaseUpdate {
    Listed {
        ticket: u64,
        result: Result<DbListing, RpcFailure>,
    },
    Got {
        ticket: u64,
        result: Result<Box<DbConnection>, RpcFailure>,
    },
    /// A save, a copy, a delete or a provided password: the first two give the connection back.
    Written {
        ticket: u64,
        result: Result<Option<Box<DbConnection>>, RpcFailure>,
    },
    UrlParsed {
        ticket: u64,
        result: Result<Box<DbParsedUrl>, RpcFailure>,
    },
    TestStep {
        ticket: u64,
        step: DbTestStep,
    },
    TestDone {
        ticket: u64,
        result: Result<Box<DbTestResult>, RpcFailure>,
    },
    Node {
        ticket: u64,
        result: Result<DbNodeContent, RpcFailure>,
    },
    SshChoices {
        ticket: u64,
        result: Result<Vec<DbSshChoice>, RpcFailure>,
    },
    Refreshed {
        ticket: u64,
        result: Result<(), RpcFailure>,
    },
    SessionOpened {
        ticket: u64,
        result: Result<String, RpcFailure>,
    },
    SessionClosed {
        ticket: u64,
        result: Result<(), RpcFailure>,
    },
    TableDescribed {
        ticket: u64,
        result: Result<Box<DbTableDescription>, RpcFailure>,
    },
    TableBrowsed {
        ticket: u64,
        result: Result<Box<DbBrowseResponse>, RpcFailure>,
    },
    PageFetched {
        ticket: u64,
        result: Result<Box<DbResult>, RpcFailure>,
    },
    RowsCounted {
        ticket: u64,
        result: Result<DbCountResult, RpcFailure>,
    },
    QueryCanceled {
        ticket: u64,
        result: Result<bool, RpcFailure>,
    },
}

fn reply(updates: &Updates, update: DatabaseUpdate) {
    updates.send(Update::Database(update));
}

fn saved(result: Result<DbConnection, LinkError>) -> Result<Option<Box<DbConnection>>, RpcFailure> {
    result.map(|c| Some(Box::new(c))).map_err(RpcFailure::from)
}

fn done(result: Result<(), LinkError>) -> Result<Option<Box<DbConnection>>, RpcFailure> {
    result.map(|()| None).map_err(RpcFailure::from)
}

/// Runs a command on its own task and reports its answer.
pub fn dispatch(client: &HostClient, updates: &Updates, command: DatabaseCommand) {
    use DatabaseCommand as C;
    use DatabaseUpdate as U;
    let (client, updates) = (client.clone(), updates.clone());
    tokio::spawn(async move {
        let update = match command {
            C::List { ticket, workspace_id } => {
                U::Listed { ticket, result: client.list_db_connections(workspace_id).await.map_err(RpcFailure::from) }
            }
            C::Get { ticket, workspace_id, id } => {
                let result = client.get_db_connection(workspace_id, id).await.map(Box::new);
                U::Got { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::Save { ticket, save } => U::Written { ticket, result: saved(client.save_db_connection(*save).await) },
            C::Delete { ticket, workspace_id, id } => {
                U::Written { ticket, result: done(client.delete_db_connection(workspace_id, id).await) }
            }
            C::Duplicate { ticket, workspace_id, id } => {
                U::Written { ticket, result: saved(client.duplicate_db_connection(workspace_id, id).await) }
            }
            C::ProvidePassword { ticket, workspace_id, id, secrets } => {
                U::Written { ticket, result: done(client.provide_db_password(workspace_id, id, secrets).await) }
            }
            C::ParseUrl { ticket, url } => {
                let result = client.parse_db_url(url).await.map(Box::new);
                U::UrlParsed { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::Test { ticket, workspace_id, connection, secrets, stop } => {
                let steps = updates.clone();
                let test = client.test_db_connection(workspace_id, *connection, secrets, move |step| {
                    reply(&steps, U::TestStep { ticket, step });
                });
                tokio::select! {
                    result = test => U::TestDone { ticket, result: result.map(Box::new).map_err(RpcFailure::from) },
                    // The store let the test go. Dropping the call cancels it on the host, and nothing is told.
                    _ = stop => return,
                }
            }
            C::Node { ticket, workspace_id, read } => {
                U::Node { ticket, result: client.read_db_node(workspace_id, read).await.map_err(RpcFailure::from) }
            }
            C::SshChoices { ticket, workspace_id } => {
                U::SshChoices { ticket, result: client.list_db_ssh_choices(workspace_id).await.map_err(RpcFailure::from) }
            }
            C::Refresh { ticket, workspace_id, id, database, schema } => {
                let result = client.refresh_db_schema(workspace_id, id, database, schema).await;
                U::Refreshed { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::OpenSession { ticket, workspace_id, connection_id, database } => {
                let result = client.open_db_session(workspace_id, connection_id, database).await;
                U::SessionOpened { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::CloseSession { ticket, workspace_id, session_id } => {
                let result = client.close_db_session(workspace_id, session_id).await;
                U::SessionClosed { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::DescribeTable { ticket, workspace_id, id, database, schema, table } => {
                let result = client.describe_db_table(workspace_id, id, database, schema, table).await.map(Box::new);
                U::TableDescribed { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::BrowseTable { ticket, workspace_id, request } => {
                let result = client.browse_db_table(workspace_id, *request).await.map(Box::new);
                U::TableBrowsed { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::FetchPage { ticket, workspace_id, session_id, query_id, page_rows } => {
                let result = client.fetch_db_page(workspace_id, session_id, query_id, page_rows).await.map(Box::new);
                U::PageFetched { ticket, result: result.map_err(RpcFailure::from) }
            }
            C::CountRows { ticket, workspace_id, session_id, schema, table, filter, stop } => {
                let count = client.count_db_rows(workspace_id, session_id, schema, table, filter);
                tokio::select! {
                    result = count => U::RowsCounted { ticket, result: result.map_err(RpcFailure::from) },
                    _ = stop => return,
                }
            }
            C::CancelQuery { ticket, workspace_id, session_id } => {
                let result = client.cancel_db_query(workspace_id, session_id).await;
                U::QueryCanceled { ticket, result: result.map_err(RpcFailure::from) }
            }
        };
        reply(&updates, update);
    });
}

/// While there is no connection a command cannot run; the UI is told so it does not wait for an answer. A
/// secret in the command is dropped, and so overwritten, here.
pub fn refuse(updates: &Updates, command: DatabaseCommand) {
    use DatabaseCommand as C;
    use DatabaseUpdate as U;
    let failure = || RpcFailure { code: "unavailable".to_owned() };
    let update = match command {
        C::List { ticket, .. } => U::Listed { ticket, result: Err(failure()) },
        C::Get { ticket, .. } => U::Got { ticket, result: Err(failure()) },
        C::Save { ticket, .. } | C::Delete { ticket, .. } | C::Duplicate { ticket, .. } | C::ProvidePassword { ticket, .. } => {
            U::Written { ticket, result: Err(failure()) }
        }
        C::ParseUrl { ticket, .. } => U::UrlParsed { ticket, result: Err(failure()) },
        C::Test { ticket, .. } => U::TestDone { ticket, result: Err(failure()) },
        C::Node { ticket, .. } => U::Node { ticket, result: Err(failure()) },
        C::SshChoices { ticket, .. } => U::SshChoices { ticket, result: Err(failure()) },
        C::Refresh { ticket, .. } => U::Refreshed { ticket, result: Err(failure()) },
        C::OpenSession { ticket, .. } => U::SessionOpened { ticket, result: Err(failure()) },
        C::CloseSession { ticket, .. } => U::SessionClosed { ticket, result: Err(failure()) },
        C::DescribeTable { ticket, .. } => U::TableDescribed { ticket, result: Err(failure()) },
        C::BrowseTable { ticket, .. } => U::TableBrowsed { ticket, result: Err(failure()) },
        C::FetchPage { ticket, .. } => U::PageFetched { ticket, result: Err(failure()) },
        C::CountRows { ticket, .. } => U::RowsCounted { ticket, result: Err(failure()) },
        C::CancelQuery { ticket, .. } => U::QueryCanceled { ticket, result: Err(failure()) },
    };
    reply(updates, update);
}
