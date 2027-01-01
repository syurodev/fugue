//! Database connections over the Host API (FUG-528): the connection, the list of them and what a pasted URL
//! said, as plain values for the UI. Their choices are in `database_settings.rs`, the tree and test values
//! in `database_catalog.rs`, the calls in `database_calls.rs` and the link commands in `database_link.rs`.
//!
//! What to keep:
//! - No protobuf type leaves the hostlink.
//! - `DbConnection` holds host and user names: no derived `Debug`.

use super::database_settings::{DbAuth, DbEngine, DbSaveMode, DbScope, DbSslMode};
use super::pb::database as pb;
use super::pb::ssh as ssh_pb;
use super::redacted::redacted_debug;

/// A stored connection as the host gave it, or a form's draft of one. It never holds a password. While the
/// vault is locked only `id`, `name`, `scope` and `workspace_id` are filled.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbConnection {
    pub id: String,
    pub name: String,
    pub engine: DbEngine,
    pub host: String,
    pub port: u32,
    pub database: String,
    pub user: String,
    pub auth: DbAuth,
    pub save_mode: DbSaveMode,
    pub ssh_config_id: String,
    pub ssl_mode: DbSslMode,
    pub ssl_ca_path: String,
    pub ssl_cert_path: String,
    pub ssl_key_path: String,
    /// `dev`, `uat`, `stg`, `prod` or a custom label. Required on save.
    pub env_label: String,
    /// Empty or `#rrggbb`: data the user chose, passed on as text.
    pub color: String,
    pub comment: String,
    pub schema_filter: Vec<String>,
    pub sensitive_columns: Vec<String>,
    pub warn_before_prod_writes: bool,
    pub scope: DbScope,
    pub workspace_id: String,
    /// The host's word, ignored on save, as are `has_key_password`, `prod_like` and `updated_at_ms`.
    pub has_password: bool,
    pub has_key_password: bool,
    pub prod_like: bool,
    pub updated_at_ms: i64,
}

redacted_debug!(DbConnection, "DbConnection", id);

impl DbConnection {
    /// The start of a new connection's form.
    pub fn draft() -> Self {
        Self {
            engine: DbEngine::Postgres,
            auth: DbAuth::UserPassword,
            save_mode: DbSaveMode::Forever,
            scope: DbScope::Global,
            warn_before_prod_writes: true,
            ..Self::default()
        }
    }
}

impl From<pb::DbConnection> for DbConnection {
    fn from(c: pb::DbConnection) -> Self {
        let ssl = c.ssl.unwrap_or_default();
        Self {
            engine: DbEngine::from_wire(c.engine),
            auth: DbAuth::from_wire(c.auth),
            save_mode: DbSaveMode::from_wire(c.save_mode),
            ssl_mode: DbSslMode::from_wire(ssl.mode),
            scope: DbScope::from_wire(c.scope_kind),
            warn_before_prod_writes: c.warn_before_prod_writes.unwrap_or(true),
            updated_at_ms: c.updated_at.map_or(0, |t| t.seconds.saturating_mul(1000).saturating_add(i64::from(t.nanos / 1_000_000))),
            id: c.id,
            name: c.name,
            host: c.host,
            port: c.port,
            database: c.database,
            user: c.user,
            ssh_config_id: c.ssh_config_id,
            ssl_ca_path: ssl.ca_path,
            ssl_cert_path: ssl.cert_path,
            ssl_key_path: ssl.key_path,
            env_label: c.env_label,
            color: c.color,
            comment: c.comment,
            schema_filter: c.schema_filter,
            sensitive_columns: c.sensitive_columns,
            workspace_id: c.workspace_id,
            has_password: c.has_password,
            has_key_password: c.has_key_password,
            prod_like: c.prod_like,
        }
    }
}

/// What a request carries: the fields a client may set.
impl From<DbConnection> for pb::DbConnection {
    fn from(c: DbConnection) -> Self {
        Self {
            engine: c.engine.wire(),
            auth: c.auth.wire(),
            save_mode: c.save_mode.wire(),
            scope_kind: c.scope.wire(),
            ssl: Some(pb::DbSsl { mode: c.ssl_mode.wire(), ca_path: c.ssl_ca_path, cert_path: c.ssl_cert_path, key_path: c.ssl_key_path }),
            warn_before_prod_writes: Some(c.warn_before_prod_writes),
            id: c.id,
            name: c.name,
            host: c.host,
            port: c.port,
            database: c.database,
            user: c.user,
            ssh_config_id: c.ssh_config_id,
            env_label: c.env_label,
            color: c.color,
            comment: c.comment,
            schema_filter: c.schema_filter,
            sensitive_columns: c.sensitive_columns,
            workspace_id: c.workspace_id,
            ..Default::default()
        }
    }
}

/// An SSH configuration a connection may tunnel through: what is needed to choose one, and nothing of how it
/// signs in.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbSshChoice {
    pub id: String,
    pub name: String,
    /// A global connection may use only a global one.
    pub scope: DbScope,
}

redacted_debug!(DbSshChoice, "DbSshChoice", id);

impl From<ssh_pb::SshConfig> for DbSshChoice {
    fn from(c: ssh_pb::SshConfig) -> Self {
        let scope = match ssh_pb::SshScopeKind::try_from(c.scope_kind) {
            Ok(ssh_pb::SshScopeKind::Global) => DbScope::Global,
            Ok(ssh_pb::SshScopeKind::Workspace) => DbScope::Workspace,
            _ => DbScope::Unknown,
        };
        Self { id: c.id, name: c.name, scope }
    }
}

/// The connections of a workspace as listed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DbListing {
    pub connections: Vec<DbConnection>,
    /// The vault is locked: names only.
    pub details_withheld: bool,
}

/// What a pasted URL said. It never holds the password: `pending_id` names the one the host keeps for five
/// minutes, for the same host, port, CA file and no weaker SSL mode. One save gets it, whatever comes of it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct DbParsedUrl {
    pub engine: DbEngine,
    pub host: String,
    pub port: u32,
    pub database: String,
    pub user: String,
    pub ssl_mode: DbSslMode,
    pub ssl_ca_path: String,
    pub ssl_cert_path: String,
    pub ssl_key_path: String,
    pub password_present: bool,
    pub pending_id: String,
}

redacted_debug!(DbParsedUrl, "DbParsedUrl", password_present);

impl DbParsedUrl {
    pub(crate) fn from_wire(response: pb::ParseConnectionUrlResponse) -> Self {
        let c = DbConnection::from(response.connection.unwrap_or_default());
        Self {
            engine: c.engine,
            host: c.host,
            port: c.port,
            database: c.database,
            user: c.user,
            ssl_mode: c.ssl_mode,
            ssl_ca_path: c.ssl_ca_path,
            ssl_cert_path: c.ssl_cert_path,
            ssl_key_path: c.ssl_key_path,
            password_present: response.password_present,
            pending_id: response.pending_id,
        }
    }
}

#[cfg(test)]
#[path = "database_tests.rs"]
mod tests;
