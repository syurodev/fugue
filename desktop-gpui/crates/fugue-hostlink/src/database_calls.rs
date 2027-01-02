//! The typed calls of `DatabaseService` (FUG-528) and what a request that holds a secret needs.
//!
//! What to keep: a password, a key password and a pasted URL are a `SecretText` (no `Clone`, nothing in its
//! `Debug`, overwritten when dropped). It moves into the request, and a `WipeOnDrop` guard overwrites the
//! request's field when the call ends or its task is dropped. The encoded bytes on the transport and the
//! HTTP/2 buffers are freed, not overwritten (README "How to add a module", step 8).

use zeroize::Zeroize;

use super::client::HostClient;
use super::database::{DbConnection, DbListing, DbParsedUrl, DbSshChoice};
use super::database_catalog::{DbIdent, DbNodeContent, DbTestResult, DbTestStep};
use super::error::LinkError;
use super::methods::{
    DELETE_CONNECTION_RPC, DUPLICATE_CONNECTION_RPC, GET_CONNECTION_RPC, LIST_CONNECTIONS_RPC, LIST_DATABASES_RPC, LIST_OBJECTS_RPC,
    LIST_SCHEMAS_RPC, LIST_SSH_CONFIGS_RPC, PARSE_CONNECTION_URL_RPC, PROVIDE_PASSWORD_RPC, REFRESH_SCHEMA_RPC, SAVE_CONNECTION_RPC,
    TEST_CONNECTION_RPC,
};
use super::pb::database as pb;
use super::pb::ssh as ssh_pb;
use super::vault::{SecretText, Wipe, WipeOnDrop};

/// What was typed into a form and is not part of the connection. `None` keeps what the host holds.
#[derive(Default)]
pub struct DbSecrets {
    pub password: Option<SecretText>,
    pub key_password: Option<SecretText>,
    /// The handle of a parsed URL's password (`DbParsedUrl::pending_id`). A typed `password` wins over it.
    pub pending_id: String,
}

/// A connection to create (empty `id`) or to update.
#[derive(Default)]
pub struct DbSave {
    pub connection: DbConnection,
    pub secrets: DbSecrets,
    pub clear_password: bool,
    pub clear_key_password: bool,
}

/// The read one tree node needs, or the form of a saved connection.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DbNodeRead {
    Databases {
        id: String,
    },
    Schemas {
        id: String,
        database: String,
    },
    Objects {
        id: String,
        database: String,
        schema: String,
    },
    /// Every schema the server has, without the connection's filter, so that a form can offer a hidden one.
    AllSchemas {
        id: String,
        database: String,
    },
}

impl Wipe for pb::SaveConnectionRequest {
    fn wipe(&mut self) {
        self.password.zeroize();
        self.key_password.zeroize();
    }
}

impl Wipe for pb::TestConnectionRequest {
    fn wipe(&mut self) {
        self.password.zeroize();
        self.key_password.zeroize();
    }
}

impl Wipe for pb::ProvidePasswordRequest {
    fn wipe(&mut self) {
        self.password.zeroize();
        self.key_password.zeroize();
    }
}

impl Wipe for pb::ParseConnectionUrlRequest {
    fn wipe(&mut self) {
        self.url.zeroize();
    }
}

/// The bytes of a secret, moved and not copied.
fn bytes(secret: Option<SecretText>) -> Vec<u8> {
    secret.map(SecretText::into_bytes).unwrap_or_default()
}

pub(crate) fn save_request(save: DbSave) -> WipeOnDrop<pb::SaveConnectionRequest> {
    WipeOnDrop(pb::SaveConnectionRequest {
        connection: Some(save.connection.into()),
        password: bytes(save.secrets.password),
        clear_password: save.clear_password,
        key_password: bytes(save.secrets.key_password),
        clear_key_password: save.clear_key_password,
        pending_id: save.secrets.pending_id,
    })
}

pub(crate) fn test_request(workspace_id: String, connection: DbConnection, secrets: DbSecrets) -> WipeOnDrop<pb::TestConnectionRequest> {
    WipeOnDrop(pb::TestConnectionRequest {
        connection: Some(connection.into()),
        workspace_id,
        password: bytes(secrets.password),
        key_password: bytes(secrets.key_password),
        pending_id: secrets.pending_id,
    })
}

pub(crate) fn provide_request(workspace_id: String, id: String, secrets: DbSecrets) -> WipeOnDrop<pb::ProvidePasswordRequest> {
    WipeOnDrop(pb::ProvidePasswordRequest {
        id,
        workspace_id,
        password: bytes(secrets.password),
        key_password: bytes(secrets.key_password),
        expected_updated_at: None,
    })
}

pub(crate) fn url_request(url: SecretText) -> WipeOnDrop<pb::ParseConnectionUrlRequest> {
    WipeOnDrop(pb::ParseConnectionUrlRequest { url: url.into_string() })
}

fn schemas_request(workspace_id: String, id: String, database: String, ignore_filter: bool) -> pb::ListSchemasRequest {
    pb::ListSchemasRequest { id, workspace_id, database, ignore_filter }
}

fn connection_of(connection: Option<pb::DbConnection>) -> Result<DbConnection, LinkError> {
    connection.map(DbConnection::from).ok_or(LinkError::Protocol("the host answered without the connection"))
}

impl HostClient {
    pub(crate) async fn list_db_connections(&self, workspace_id: String) -> Result<DbListing, LinkError> {
        let response = self.unary(&LIST_CONNECTIONS_RPC, &pb::ListConnectionsRequest { workspace_id }).await?;
        let connections = response.connections.into_iter().map(DbConnection::from).collect();
        Ok(DbListing { connections, details_withheld: response.details_withheld })
    }

    pub(crate) async fn get_db_connection(&self, workspace_id: String, id: String) -> Result<DbConnection, LinkError> {
        connection_of(self.unary(&GET_CONNECTION_RPC, &pb::GetConnectionRequest { id, workspace_id }).await?.connection)
    }

    pub(crate) async fn save_db_connection(&self, save: DbSave) -> Result<DbConnection, LinkError> {
        let request = save_request(save);
        connection_of(self.unary(&SAVE_CONNECTION_RPC, &request.0).await?.connection)
    }

    pub(crate) async fn delete_db_connection(&self, workspace_id: String, id: String) -> Result<(), LinkError> {
        self.unary(&DELETE_CONNECTION_RPC, &pb::DeleteConnectionRequest { id, workspace_id }).await.map(drop)
    }

    /// The host picks the copy's name; a copy has no password.
    pub(crate) async fn duplicate_db_connection(&self, workspace_id: String, id: String) -> Result<DbConnection, LinkError> {
        let request = pb::DuplicateConnectionRequest { id, workspace_id, name: String::new() };
        connection_of(self.unary(&DUPLICATE_CONNECTION_RPC, &request).await?.connection)
    }

    pub(crate) async fn parse_db_url(&self, url: SecretText) -> Result<DbParsedUrl, LinkError> {
        let request = url_request(url);
        Ok(DbParsedUrl::from_wire(self.unary(&PARSE_CONNECTION_URL_RPC, &request.0).await?))
    }

    pub(crate) async fn provide_db_password(&self, workspace_id: String, id: String, secrets: DbSecrets) -> Result<(), LinkError> {
        let request = provide_request(workspace_id, id, secrets);
        self.unary(&PROVIDE_PASSWORD_RPC, &request.0).await.map(drop)
    }

    /// Runs one test and hands each step to `on_step` as it comes. Dropping the future cancels the test.
    pub(crate) async fn test_db_connection(
        &self,
        workspace_id: String,
        connection: DbConnection,
        secrets: DbSecrets,
        mut on_step: impl FnMut(DbTestStep),
    ) -> Result<DbTestResult, LinkError> {
        use pb::test_connection_response::Event;
        // The request is sent when the stream is open: it is dropped, and wiped, before the steps are read.
        let mut stream = {
            let request = test_request(workspace_id, connection, secrets);
            self.stream(&TEST_CONNECTION_RPC, &request.0).await?
        };
        while let Some(message) = stream.next().await? {
            match message.event {
                Some(Event::Step(step)) => on_step(step.into()),
                Some(Event::Result(result)) => return Ok(result.into()),
                None => {}
            }
        }
        // A stream that ends without its result is a failed call, not a passed test.
        Err(LinkError::Protocol("the test ended without a result"))
    }

    pub(crate) async fn read_db_node(&self, workspace_id: String, read: DbNodeRead) -> Result<DbNodeContent, LinkError> {
        Ok(match read {
            DbNodeRead::Databases { id } => {
                let response = self.unary(&LIST_DATABASES_RPC, &pb::ListDatabasesRequest { id, workspace_id }).await?;
                DbNodeContent::Databases(response.databases.into_iter().map(DbIdent::of).collect())
            }
            DbNodeRead::Schemas { id, database } => self.db_schemas(schemas_request(workspace_id, id, database, false)).await?,
            DbNodeRead::AllSchemas { id, database } => self.db_schemas(schemas_request(workspace_id, id, database, true)).await?,
            DbNodeRead::Objects { id, database, schema } => {
                let request = pb::ListObjectsRequest { id, workspace_id, database, schema };
                let response = self.unary(&LIST_OBJECTS_RPC, &request).await?;
                DbNodeContent::Objects {
                    objects: response.objects.into_iter().map(Into::into).collect(),
                    warnings: response.warnings.into_iter().map(Into::into).collect(),
                }
            }
        })
    }

    async fn db_schemas(&self, request: pb::ListSchemasRequest) -> Result<DbNodeContent, LinkError> {
        let response = self.unary(&LIST_SCHEMAS_RPC, &request).await?;
        Ok(DbNodeContent::Schemas {
            database_name: DbIdent::of(response.database_name),
            schemas: response.schemas.into_iter().map(Into::into).collect(),
            warnings: response.warnings.into_iter().map(Into::into).collect(),
        })
    }

    /// The SSH configurations of the workspace and the global ones.
    pub(crate) async fn list_db_ssh_choices(&self, workspace_id: String) -> Result<Vec<DbSshChoice>, LinkError> {
        let response = self.unary(&LIST_SSH_CONFIGS_RPC, &ssh_pb::ListRequest { workspace_id }).await?;
        Ok(response.configs.into_iter().map(DbSshChoice::from).collect())
    }

    /// Drops the host's cache of the schema, or of the whole database when `schema` is empty.
    pub(crate) async fn refresh_db_schema(
        &self,
        workspace_id: String,
        id: String,
        database: String,
        schema: String,
    ) -> Result<(), LinkError> {
        let request = pb::RefreshSchemaRequest { id, workspace_id, database, schema };
        self.unary(&REFRESH_SCHEMA_RPC, &request).await.map(drop)
    }
}
