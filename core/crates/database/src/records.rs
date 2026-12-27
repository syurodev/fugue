//! The `database_connections` rows and their sealed body, as the Go host writes them.

use fugue_platform::errcode::{Code, Error};
use fugue_storage::db_error;
use fugue_storage::rusqlite::{self, params, OptionalExtension};
use fugue_vault::{RecordBinding, Snapshot, Vault};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::model::{Auth, Connection, Engine, SaveMode, Scope, ScopeKind, Settings, SslMode, Summary};
use crate::time::{from_millis, millis};

pub(crate) const KEY_ID: &str = "v1";
const RECORD_TYPE: &str = "database_connection";
pub(crate) const COLUMNS: &str = "connection_id, scope_kind, scope_id, name, ssh_config_id, key_id, sealed_body, created_at, updated_at";

/// The sealed part of a record. It holds no secret, only the references to those in the secret
/// store.
#[derive(Serialize, Deserialize)]
pub(crate) struct Body {
    engine: Engine,
    host: String,
    port: u16,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    database: String,
    user: String,
    auth: Auth,
    pub(crate) save_mode: SaveMode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ssh_config_id: String,
    ssl_mode: SslMode,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ssl_ca_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ssl_cert_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ssl_key_path: String,
    env_label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    comment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    schema_filter: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sensitive_columns: Vec<String>,
    warn_before_prod_writes: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) password_ref: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) key_password_ref: String,
}

impl Body {
    pub(crate) fn of(c: &Connection, password_ref: String, key_password_ref: String) -> Self {
        let s = &c.settings;
        Self {
            engine: c.engine,
            host: s.host.clone(),
            port: c.port,
            database: s.database.clone(),
            user: s.user.clone(),
            auth: c.auth,
            save_mode: c.save_mode,
            ssh_config_id: s.ssh_config_id.clone(),
            ssl_mode: c.ssl_mode,
            ssl_ca_path: s.ssl_ca_path.clone(),
            ssl_cert_path: s.ssl_cert_path.clone(),
            ssl_key_path: s.ssl_key_path.clone(),
            env_label: s.env_label.clone(),
            color: s.color.clone(),
            comment: s.comment.clone(),
            schema_filter: s.schema_filter.clone(),
            sensitive_columns: s.sensitive_columns.clone(),
            warn_before_prod_writes: s.warn_before_prod_writes,
            password_ref,
            key_password_ref,
        }
    }
}

pub(crate) struct Row {
    pub(crate) id: String,
    scope_kind: String,
    scope_id: String,
    pub(crate) name: String,
    ssh_config_id: String,
    key_id: String,
    sealed: Vec<u8>,
    created_ms: i64,
    updated_ms: i64,
}

impl Row {
    pub(crate) fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            scope_kind: row.get(1)?,
            scope_id: row.get(2)?,
            name: row.get(3)?,
            ssh_config_id: row.get(4)?,
            key_id: row.get(5)?,
            sealed: row.get(6)?,
            created_ms: row.get(7)?,
            updated_ms: row.get(8)?,
        })
    }

    pub(crate) fn scope(&self) -> Result<Scope, Error> {
        let kind = ScopeKind::parse(&self.scope_kind).ok_or_else(integrity)?;
        Ok(Scope { kind, workspace_id: self.scope_id.clone() })
    }

    /// Whether a caller working in `workspace_id` sees the row: global ones always, workspace ones
    /// only in their own workspace.
    pub(crate) fn visible_in(&self, workspace_id: &str) -> bool {
        self.scope_kind == ScopeKind::Global.as_str() || (!self.scope_id.is_empty() && self.scope_id == workspace_id)
    }

    pub(crate) fn summary(&self) -> Result<Summary, Error> {
        Ok(Summary { id: self.id.clone(), name: self.name.clone(), scope: self.scope()? })
    }

    /// Opens the sealed body. `has_password` and `has_key_password` are the caller's to fill.
    pub(crate) fn open(&self, vault: &Vault) -> Result<(Connection, Body), Error> {
        let scope = self.scope()?;
        let record_type = record_type(&scope, &self.name);
        let binding = RecordBinding { record_type: &record_type, record_id: &self.id, key_id: &self.key_id };
        let plain = vault.open_record(binding, &self.sealed).map_err(|e| Error::wrap(e.code(), "open database connection", e))?;
        // Only the fact: the cause would quote the record.
        let body: Body = serde_json::from_slice(plain.reveal()).map_err(|_| Error::new(Code::Internal, "decode database connection"))?;
        // The SSH reference is both a column (for the usage query) and sealed; they must agree, so
        // an edit of the database cannot point a connection elsewhere.
        if body.ssh_config_id != self.ssh_config_id {
            return Err(integrity());
        }
        let settings = Settings {
            name: self.name.clone(),
            host: body.host.clone(),
            database: body.database.clone(),
            user: body.user.clone(),
            ssh_config_id: self.ssh_config_id.clone(),
            ssl_ca_path: body.ssl_ca_path.clone(),
            ssl_cert_path: body.ssl_cert_path.clone(),
            ssl_key_path: body.ssl_key_path.clone(),
            env_label: body.env_label.clone(),
            color: body.color.clone(),
            comment: body.comment.clone(),
            schema_filter: body.schema_filter.clone(),
            sensitive_columns: body.sensitive_columns.clone(),
            warn_before_prod_writes: body.warn_before_prod_writes,
        };
        let connection = Connection {
            id: self.id.clone(),
            settings,
            engine: body.engine,
            port: body.port,
            auth: body.auth,
            save_mode: body.save_mode,
            ssl_mode: body.ssl_mode,
            scope,
            has_password: false,
            has_key_password: false,
            created_at: from_millis(self.created_ms),
            updated_at: from_millis(self.updated_ms),
        };
        Ok((connection, body))
    }
}

fn integrity() -> Error {
    Error::new(Code::Internal, "database connection failed its integrity check")
}

/// Identity and scope are authenticated with the record. Each part carries its length, so two
/// different (scope, name) pairs never give the same text.
fn record_type(scope: &Scope, name: &str) -> String {
    let mut out = String::from(RECORD_TYPE);
    for part in [scope.kind.as_str(), &scope.workspace_id, name] {
        out.push_str(&format!(":{}:{part}", part.len()));
    }
    out
}

fn seal(vault: &Vault, c: &Connection, body: &Body) -> Result<Vec<u8>, Error> {
    let plain = Zeroizing::new(serde_json::to_vec(body).map_err(|_| Error::new(Code::Internal, "encode database connection"))?);
    let record_type = record_type(&c.scope, &c.settings.name);
    let binding = RecordBinding { record_type: &record_type, record_id: &c.id, key_id: KEY_ID };
    vault.seal_record(binding, &plain).map_err(|e| Error::wrap(e.code(), "seal database connection", e))
}

pub(crate) fn not_found() -> Error {
    Error::new(Code::DatabaseNotFound, "database connection not found")
}

/// The row of `id` as `workspace_id` sees it: one of another workspace is reported like a missing
/// one.
pub(crate) fn load_visible(conn: &rusqlite::Connection, id: &str, workspace_id: &str) -> Result<Row, Error> {
    let sql = format!("SELECT {COLUMNS} FROM database_connections WHERE connection_id = ?1");
    let row = conn.query_row(&sql, [id], Row::read).optional().map_err(|e| db_error("read database connection", e))?;
    row.filter(|row| row.visible_in(workspace_id)).ok_or_else(not_found)
}

pub(crate) fn insert(conn: &rusqlite::Connection, vault: &Vault, c: &Connection, body: &Body) -> Result<(), Error> {
    let sealed = seal(vault, c, body)?;
    let sql = format!("INSERT INTO database_connections ({COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)");
    let s = &c.settings;
    let (created, updated) = (millis(c.created_at), millis(c.updated_at));
    let values = params![c.id, c.scope.kind.as_str(), c.scope.workspace_id, s.name, s.ssh_config_id, KEY_ID, sealed, created, updated];
    conn.execute(&sql, values).map_err(|e| db_error("insert database connection", e))?;
    Ok(())
}

pub(crate) fn update(conn: &rusqlite::Connection, vault: &Vault, c: &Connection, body: &Body) -> Result<(), Error> {
    let sealed = seal(vault, c, body)?;
    let sql = "UPDATE database_connections SET name = ?1, ssh_config_id = ?2, key_id = ?3, sealed_body = ?4, updated_at = ?5 \
               WHERE connection_id = ?6";
    let s = &c.settings;
    conn.execute(sql, params![s.name, s.ssh_config_id, KEY_ID, sealed, millis(c.updated_at), c.id])
        .map_err(|e| db_error("update database connection", e))?;
    Ok(())
}

/// Commits `tx` only under the unlock `epoch` was taken in: a change that waited across a lock is
/// refused, and a lock waits for a commit under way.
pub(crate) fn commit_under(tx: rusqlite::Transaction<'_>, vault: &Vault, epoch: &Snapshot, what: &'static str) -> Result<(), Error> {
    vault.with_unlocked(epoch, || tx.commit().map_err(|e| db_error(what, e)))
}

pub(crate) fn name_taken(conn: &rusqlite::Connection, scope: &Scope, name: &str, except_id: &str) -> Result<bool, Error> {
    let sql = "SELECT COUNT(*) FROM database_connections WHERE scope_kind = ?1 AND scope_id = ?2 AND name = ?3 AND connection_id <> ?4";
    let count: i64 = conn
        .query_row(sql, params![scope.kind.as_str(), scope.workspace_id, name, except_id], |r| r.get(0))
        .map_err(|e| db_error("check database connection name", e))?;
    Ok(count > 0)
}

pub(crate) fn count_in_scope(conn: &rusqlite::Connection, scope: &Scope) -> Result<i64, Error> {
    let sql = "SELECT COUNT(*) FROM database_connections WHERE scope_kind = ?1 AND scope_id = ?2";
    conn.query_row(sql, params![scope.kind.as_str(), scope.workspace_id], |r| r.get(0))
        .map_err(|e| db_error("count database connections", e))
}
