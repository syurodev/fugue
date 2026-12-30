//! The `ssh_configs` rows of `store.go`, as the Go host writes them: identity, scope and the jump
//! reference in the clear, everything else sealed and bound to them. These run on the database
//! thread.

use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_storage::db_error;
use fugue_storage::rusqlite::{self, Connection, OptionalExtension};
use fugue_vault::{RecordBinding, Vault};
use serde::{Deserialize, Deserializer, Serialize};

use super::model::{invalid, Auth, Config, SaveMode, Scope, ScopeKind};
use crate::services::gojson;

const KEY_ID: &str = "v1";
const COLUMNS: &str = "config_id, scope_kind, scope_id, name, proxy_jump_id, key_id, sealed_body, created_at, updated_at";

/// The sealed part of a row. It holds no secret, only the reference to one in the secret store.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Body {
    pub(crate) host: String,
    pub(crate) port: u32,
    pub(crate) user: String,
    pub(crate) auth: Auth,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) proxy_jump_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) key_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) secret_ref: String,
    pub(crate) save_mode: SaveMode,
    #[serde(default, deserialize_with = "or_empty", skip_serializing_if = "Vec::is_empty")]
    pub(crate) trusted_host_keys: Vec<String>,
}

fn or_empty<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<String>, D::Error> {
    Option::deserialize(from).map(Option::unwrap_or_default)
}

impl Body {
    /// What `config` seals; the caller sets `secret_ref`.
    pub(crate) fn of(config: &Config) -> Self {
        Self {
            host: config.host.clone(),
            port: config.port,
            user: config.user.clone(),
            auth: config.auth,
            proxy_jump_id: config.proxy_jump_id.clone(),
            key_path: config.key_path.clone(),
            secret_ref: String::new(),
            save_mode: config.save_mode,
            trusted_host_keys: config.trusted_host_keys.clone(),
        }
    }
}

/// One `ssh_configs` row.
pub(crate) struct Row {
    pub(crate) id: String,
    pub(crate) scope_kind: String,
    pub(crate) scope_id: String,
    pub(crate) name: String,
    pub(crate) proxy_jump_id: String,
    key_id: String,
    sealed: Vec<u8>,
    created_ms: i64,
    updated_ms: i64,
}

/// Global rows are visible from everywhere, workspace rows only from their own workspace.
pub(crate) fn visible_in(kind: &str, scope_id: &str, workspace_id: &str) -> bool {
    kind == "global" || (!scope_id.is_empty() && scope_id == workspace_id)
}

impl Row {
    fn scan(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            scope_kind: row.get(1)?,
            scope_id: row.get(2)?,
            name: row.get(3)?,
            proxy_jump_id: row.get(4)?,
            key_id: row.get(5)?,
            sealed: row.get(6)?,
            created_ms: row.get(7)?,
            updated_ms: row.get(8)?,
        })
    }

    pub(crate) fn scope(&self) -> Result<Scope, Error> {
        let kind = match self.scope_kind.as_str() {
            "global" => ScopeKind::Global,
            "workspace" => ScopeKind::Workspace,
            _ => return Err(Error::new(Code::Internal, "ssh configuration failed its integrity check")),
        };
        Ok(Scope { kind, workspace_id: self.scope_id.clone() })
    }

    /// The configuration and its sealed part. `has_secret` is left for the caller.
    pub(crate) fn open(&self, vault: &Vault) -> Result<(Config, Body), Error> {
        let record_type = record_type(&self.scope_kind, &self.scope_id, &self.name);
        let binding = RecordBinding { record_type: &record_type, record_id: &self.id, key_id: &self.key_id };
        let plain = vault.open_record(binding, &self.sealed).map_err(|e| Error::wrap(e.code(), "open ssh configuration", e))?;
        // The cause is not kept: a decoding error can quote the record.
        let body: Body = serde_json::from_slice(plain.reveal()).map_err(|_| Error::new(Code::Internal, "decode ssh configuration"))?;
        // The jump is both a column and sealed: they must agree, so that a database edit cannot
        // repoint a configuration at another jump.
        if body.proxy_jump_id != self.proxy_jump_id {
            return Err(Error::new(Code::Internal, "ssh configuration failed its integrity check"));
        }
        let millis = |ms: i64| Duration::from_millis(u64::try_from(ms).unwrap_or_default());
        let config = Config {
            id: self.id.clone(),
            name: self.name.clone(),
            host: body.host.clone(),
            port: body.port,
            user: body.user.clone(),
            auth: body.auth,
            key_path: body.key_path.clone(),
            save_mode: body.save_mode,
            proxy_jump_id: self.proxy_jump_id.clone(),
            trusted_host_keys: body.trusted_host_keys.clone(),
            scope: self.scope()?,
            has_secret: false,
            created_at: millis(self.created_ms),
            updated_at: millis(self.updated_ms),
        };
        Ok((config, body))
    }
}

/// Identity and scope, each part length-prefixed, so that no two pairs give the same string.
fn record_type(scope_kind: &str, scope_id: &str, name: &str) -> String {
    let mut out = String::from("ssh_config");
    for part in [scope_kind, scope_id, name] {
        out.push_str(&format!(":{}:{part}", part.len()));
    }
    out
}

fn millis(at: Duration) -> i64 {
    i64::try_from(at.as_millis()).unwrap_or(i64::MAX)
}

fn seal(vault: &Vault, config: &Config, body: &Body) -> Result<Vec<u8>, Error> {
    let body = Body { proxy_jump_id: config.proxy_jump_id.clone(), ..body.clone() };
    let plain = gojson::marshal(&body).map_err(|_| Error::new(Code::Internal, "encode ssh configuration"))?;
    let record_type = record_type(config.scope.kind.as_str(), &config.scope.workspace_id, &config.name);
    let binding = RecordBinding { record_type: &record_type, record_id: &config.id, key_id: KEY_ID };
    vault.seal_record(binding, &plain).map_err(|e| Error::wrap(e.code(), "seal ssh configuration", e))
}

pub(crate) fn insert(conn: &Connection, vault: &Vault, config: &Config, body: &Body) -> Result<(), Error> {
    let sealed = seal(vault, config, body)?;
    let sql = format!("INSERT INTO ssh_configs ({COLUMNS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)");
    let values = rusqlite::params![
        config.id,
        config.scope.kind.as_str(),
        config.scope.workspace_id,
        config.name,
        config.proxy_jump_id,
        KEY_ID,
        sealed,
        millis(config.created_at),
        millis(config.updated_at)
    ];
    conn.execute(&sql, values).map_err(|e| db_error("insert ssh configuration", e))?;
    Ok(())
}

pub(crate) fn update(conn: &Connection, vault: &Vault, config: &Config, body: &Body) -> Result<(), Error> {
    let sealed = seal(vault, config, body)?;
    let sql = "UPDATE ssh_configs SET name = ?, proxy_jump_id = ?, key_id = ?, sealed_body = ?, updated_at = ? WHERE config_id = ?";
    let values = rusqlite::params![config.name, config.proxy_jump_id, KEY_ID, sealed, millis(config.updated_at), config.id];
    conn.execute(sql, values).map_err(|e| db_error("update ssh configuration", e))?;
    Ok(())
}

fn rows(conn: &Connection, tail: &str, params: impl rusqlite::Params) -> Result<Vec<Row>, Error> {
    let fail = |e| db_error("list ssh configurations", e);
    let mut statement = conn.prepare(&format!("SELECT {COLUMNS} FROM ssh_configs {tail}")).map_err(fail)?;
    let found = statement.query_map(params, Row::scan).map_err(fail)?;
    found.collect::<rusqlite::Result<Vec<_>>>().map_err(fail)
}

/// The global rows and, with a workspace id, those of that workspace.
pub(crate) fn listed(conn: &Connection, workspace_id: &str) -> Result<Vec<Row>, Error> {
    let tail = "WHERE scope_kind = 'global' OR (scope_kind = 'workspace' AND scope_id = ? AND scope_id <> '') \
                ORDER BY scope_kind, name, config_id";
    rows(conn, tail, [workspace_id])
}

/// The rows that name `id` as their jump, of every scope.
pub(crate) fn referrers(conn: &Connection, id: &str) -> Result<Vec<Row>, Error> {
    rows(conn, "WHERE proxy_jump_id = ? ORDER BY name, config_id", [id])
}

fn not_found() -> Error {
    Error::new(Code::SSHNotFound, "ssh configuration not found")
}

/// The row of `id`, whatever its scope.
pub(crate) fn load(conn: &Connection, id: &str) -> Result<Row, Error> {
    let sql = format!("SELECT {COLUMNS} FROM ssh_configs WHERE config_id = ?");
    let found = conn.query_row(&sql, [id], Row::scan).optional().map_err(|e| db_error("read ssh configuration", e))?;
    found.ok_or_else(not_found)
}

/// A row of another workspace is not found, the same as one that does not exist.
pub(crate) fn load_visible(conn: &Connection, id: &str, workspace_id: &str) -> Result<Row, Error> {
    let row = load(conn, id)?;
    if !visible_in(&row.scope_kind, &row.scope_id, workspace_id) {
        return Err(not_found());
    }
    Ok(row)
}

fn count(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Result<i64, Error> {
    conn.query_row(sql, params, |row| row.get(0)).map_err(|e| db_error("count ssh configurations", e))
}

pub(crate) fn name_taken(conn: &Connection, scope: &Scope, name: &str, except: &str) -> Result<bool, Error> {
    let sql = "SELECT COUNT(*) FROM ssh_configs WHERE scope_kind = ? AND scope_id = ? AND name = ? AND config_id <> ?";
    Ok(count(conn, sql, [scope.kind.as_str(), &scope.workspace_id, name, except])? > 0)
}

pub(crate) fn count_in_scope(conn: &Connection, scope: &Scope) -> Result<i64, Error> {
    let sql = "SELECT COUNT(*) FROM ssh_configs WHERE scope_kind = ? AND scope_id = ?";
    count(conn, sql, [scope.kind.as_str(), &scope.workspace_id])
}

/// SSH-06 for configuration `id` naming `jump`: the jump exists in a scope the configuration
/// sees, is not the configuration itself, has no jump of its own, and the configuration is not
/// itself a jump.
pub(crate) fn check_jump(conn: &Connection, id: &str, scope: &Scope, jump: &str) -> Result<(), Error> {
    if jump.is_empty() {
        return Ok(());
    }
    if jump == id {
        return Err(invalid("a configuration cannot be its own jump"));
    }
    let target = load(conn, jump).ok().filter(|row| visible_in(&row.scope_kind, &row.scope_id, &scope.workspace_id));
    let target = target.ok_or_else(|| invalid("the jump configuration does not exist in this scope"))?;
    if !target.proxy_jump_id.is_empty() {
        return Err(invalid("the jump configuration has its own jump; only one level is allowed"));
    }
    if count(conn, "SELECT COUNT(*) FROM ssh_configs WHERE proxy_jump_id = ?", [id])? > 0 {
        return Err(invalid("this configuration is used as a jump and cannot have its own jump"));
    }
    Ok(())
}

/// The database connections that tunnel through `id` (`database.ConfigUsers`), directly or
/// through a configuration whose jump is `id`: the ones the caller sees, and how many it does not.
/// Their identity and scope are not sealed.
pub(crate) fn database_users(conn: &Connection, id: &str, workspace_id: &str) -> Result<(Vec<(String, String)>, u32), Error> {
    let fail = |e| db_error("list database connection users", e);
    let sql = "SELECT scope_kind, scope_id, connection_id, name FROM database_connections \
               WHERE ssh_config_id = ?1 \
                  OR ssh_config_id IN (SELECT config_id FROM ssh_configs WHERE proxy_jump_id = ?1) \
               ORDER BY name, connection_id";
    let mut statement = conn.prepare(sql).map_err(fail)?;
    let found = statement
        .query_map([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get(2)?, row.get(3)?)))
        .map_err(fail)?;
    let (mut visible, mut hidden) = (Vec::new(), 0);
    for row in found {
        let (kind, scope_id, id, name) = row.map_err(fail)?;
        if visible_in(&kind, &scope_id, workspace_id) {
            visible.push((id, name));
        } else {
            hidden += 1;
        }
    }
    Ok((visible, hidden))
}
