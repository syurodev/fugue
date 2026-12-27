//! The workspaces table. A failed read or write is a failure, never "not found".

use fugue_storage::rusqlite::{params, Connection, OptionalExtension, Row};

use super::Workspace;
use crate::{Error, Kind, Result};

/// The stored metadata of a workspace; the files are the truth for its configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub config_revision: i64,
    pub policy_revision: i64,
    pub config_hash: String,
    pub accepted_hash: String,
    pub missing_roots: Vec<String>,
    pub created_at: String,
}

/// Where the workspaces table is. A call of [`Records::run`] is one short step on the database:
/// no file system work runs inside one, so a file system that does not answer holds up no other
/// user of the database.
pub trait Records {
    fn run<T: Send + 'static>(&self, step: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T>;

    /// Told of a change as soon as it is stored. The call that made it can still fail at what it
    /// does after that, and the change stands: who announces changes announces this one then too.
    /// `config` is the `fugue.toml` that [`Workspace::config_hash`] is of.
    fn stored(&self, _workspace: &Workspace, _config: &[u8]) {}
}

impl Records for Connection {
    fn run<T: Send + 'static>(&self, step: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
        step(self)
    }
}

const SELECT: &str = "SELECT workspace_id, config_revision, policy_revision, config_hash, accepted_config_hash, missing_roots, created_at \
                      FROM workspaces";

fn failed() -> Error {
    Error::new(Kind::WriteFailed, "the workspace table could not be read or written")
}

fn gone() -> Error {
    Error::new(Kind::NotFound, "workspace not found")
}

fn record(row: &Row<'_>) -> fugue_storage::rusqlite::Result<Record> {
    let missing: String = row.get(5)?;
    Ok(Record {
        id: row.get(0)?,
        config_revision: row.get(1)?,
        policy_revision: row.get(2)?,
        config_hash: row.get(3)?,
        accepted_hash: row.get(4)?,
        // Go writes an empty list of roots as `null`.
        missing_roots: serde_json::from_str::<Option<Vec<String>>>(&missing).ok().flatten().unwrap_or_default(),
        created_at: row.get(6)?,
    })
}

fn encoded(missing: &[String]) -> Result<String> {
    serde_json::to_string(missing).map_err(|_| failed())
}

/// The revision of the policy of the workspace `id`, which a change of one of its policy keys
/// raises; `None` when there is no such workspace.
pub fn policy_revision(db: &Connection, id: &str) -> Result<Option<i64>> {
    let read = db.query_row("SELECT policy_revision FROM workspaces WHERE workspace_id = ?1", [id], |row| row.get(0));
    read.optional().map_err(|_| failed())
}

pub(super) fn get(db: &Connection, id: &str) -> Result<Record> {
    db.query_row(&format!("{SELECT} WHERE workspace_id = ?1"), [id], record).optional().map_err(|_| failed())?.ok_or_else(gone)
}

pub(super) fn list(db: &Connection) -> Result<Vec<Record>> {
    let mut statement = db.prepare(&format!("{SELECT} ORDER BY created_at ASC")).map_err(|_| failed())?;
    let rows = statement.query_map([], record).map_err(|_| failed())?;
    rows.collect::<fugue_storage::rusqlite::Result<_>>().map_err(|_| failed())
}

pub(super) fn insert(db: &Connection, rec: &Record) -> Result<()> {
    db.execute(
        "INSERT INTO workspaces (workspace_id, config_revision, policy_revision, config_hash, accepted_config_hash, missing_roots, \
         created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            rec.id,
            rec.config_revision,
            rec.policy_revision,
            rec.config_hash,
            rec.accepted_hash,
            encoded(&rec.missing_roots)?,
            rec.created_at
        ],
    )
    .map(drop)
    .map_err(|_| Error::new(Kind::AlreadyExists, "the workspace could not be recorded"))
}

fn changed_one(rows: fugue_storage::rusqlite::Result<usize>) -> Result<()> {
    match rows {
        Ok(0) => Err(gone()),
        Ok(_) => Ok(()),
        Err(_) => Err(failed()),
    }
}

/// Replaces `was` by `now`, only if the record is still `was`: what was checked away from the
/// database is what is committed.
pub(super) fn update(db: &Connection, was: &Record, now: &Record) -> Result<()> {
    let rows = db.execute(
        "UPDATE workspaces SET config_revision = ?1, policy_revision = ?2, config_hash = ?3, accepted_config_hash = ?4, \
         missing_roots = ?5 WHERE workspace_id = ?6 AND config_revision = ?7 AND policy_revision = ?8 AND config_hash = ?9 \
         AND accepted_config_hash = ?10",
        params![
            now.config_revision,
            now.policy_revision,
            now.config_hash,
            now.accepted_hash,
            encoded(&now.missing_roots)?,
            was.id,
            was.config_revision,
            was.policy_revision,
            was.config_hash,
            was.accepted_hash
        ],
    );
    match rows {
        Ok(0) => {
            get(db, &was.id)?;
            Err(Error::new(Kind::ConfigChanged, "the workspace changed while this change was made"))
        }
        Ok(_) => Ok(()),
        Err(_) => Err(failed()),
    }
}

pub(super) fn set_missing(db: &Connection, id: &str, missing: &[String]) -> Result<()> {
    changed_one(db.execute("UPDATE workspaces SET missing_roots = ?1 WHERE workspace_id = ?2", params![encoded(missing)?, id]))
}

/// Deletes the record only if the reviewed configuration is still the stored one.
pub(super) fn delete_expected(db: &Connection, id: &str, hash: &str) -> Result<()> {
    match db.execute("DELETE FROM workspaces WHERE workspace_id = ?1 AND config_hash = ?2", [id, hash]) {
        Ok(0) => Err(Error::new(Kind::ConfigChanged, "workspace configuration hash does not match expected_hash")),
        Ok(_) => Ok(()),
        Err(_) => Err(Error::new(Kind::DeleteFailed, "the workspace record could not be removed")),
    }
}
