//! The `app_windows`, `app_preferences` and `app_state_events` tables: the port of
//! `internal/appstate`. A change and its journal row are one transaction, so a snapshot and the
//! sequence it reflects cannot disagree.
//!
//! Callers: the app state service, inside [`fugue_storage::Store::call`].

use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::is_uuid;
use fugue_storage::db_error;
use fugue_storage::rusqlite::{params, Connection, OptionalExtension};

use super::document::{validate, LAYOUT_MAX_BYTES, PREFERENCES_MAX_BYTES};

const WINDOWS_MAX: i64 = 16;
/// The newest journal rows kept.
pub(super) const JOURNAL_RETENTION: i64 = 4096;

pub(super) const WINDOW_PUT: &str = "window_put";
pub(super) const WINDOW_DELETED: &str = "window_deleted";
pub(super) const PREFERENCES_PUT: &str = "preferences_put";

/// Why a write was not made.
pub(super) enum Fault {
    Coded(Error),
    /// The revision expected is not the stored one, which is this (0 for no document).
    Conflict(u64),
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        Self::Coded(error)
    }
}

pub(super) struct Window {
    pub(super) window_id: String,
    pub(super) revision: u64,
    pub(super) layout: Vec<u8>,
    pub(super) updated_at_ms: i64,
}

/// Revision 0 means the app never saved any.
#[derive(Default)]
pub(super) struct Preferences {
    pub(super) revision: u64,
    pub(super) document: Vec<u8>,
}

/// One journal row.
pub(super) struct Change {
    pub(super) seq: u64,
    pub(super) kind: &'static str,
    pub(super) window_id: String,
    pub(super) revision: u64,
}

/// What a committed write gives: the new revision and its journal sequence.
pub(super) struct Written {
    pub(super) revision: u64,
    pub(super) seq: u64,
}

fn read_failed(what: &'static str, err: fugue_storage::rusqlite::Error) -> Error {
    Error::wrap(Code::Unavailable, what, db_error(what, err))
}

fn write_failed(what: &'static str, err: fugue_storage::rusqlite::Error) -> Error {
    Error::wrap(Code::Internal, what, db_error(what, err))
}

/// The stored numbers are never negative; a database that says otherwise is broken.
fn unsigned(n: i64) -> u64 {
    u64::try_from(n).unwrap_or_default()
}

pub(super) fn windows(db: &Connection) -> Result<Vec<Window>, Error> {
    let failed = |err| read_failed("list the app windows", err);
    let mut statement = db.prepare("SELECT window_id, revision, layout, updated_at FROM app_windows ORDER BY window_id").map_err(failed)?;
    let rows = statement
        .query_map([], |row| {
            Ok(Window { window_id: row.get(0)?, revision: unsigned(row.get(1)?), layout: row.get(2)?, updated_at_ms: row.get(3)? })
        })
        .map_err(failed)?;
    rows.collect::<Result<_, _>>().map_err(failed)
}

pub(super) fn preferences(db: &Connection) -> Result<Preferences, Error> {
    db.query_row("SELECT revision, preferences FROM app_preferences WHERE id = 1", [], |row| {
        Ok(Preferences { revision: unsigned(row.get(0)?), document: row.get(1)? })
    })
    .optional()
    .map(Option::unwrap_or_default)
    .map_err(|err| read_failed("read the app preferences", err))
}

/// The newest journal sequence, 0 for an empty journal.
pub(super) fn last_seq(db: &Connection) -> Result<u64, Error> {
    db.query_row("SELECT COALESCE(MAX(seq), 0) FROM app_state_events", [], |row| row.get(0))
        .map(unsigned)
        .map_err(|err| read_failed("read the app-state journal sequence", err))
}

/// The changes after `seq`, or `None` when some of them are no longer kept.
pub(super) fn changes_since(db: &Connection, seq: i64) -> Result<Option<Vec<Change>>, Error> {
    let failed = |err| read_failed("read the app-state journal", err);
    let oldest: Option<i64> = db.query_row("SELECT MIN(seq) FROM app_state_events", [], |row| row.get(0)).map_err(failed)?;
    if oldest.is_some_and(|oldest| seq.saturating_add(1) < oldest) {
        return Ok(None);
    }
    let mut statement =
        db.prepare("SELECT seq, kind, window_id, revision FROM app_state_events WHERE seq > ?1 ORDER BY seq").map_err(failed)?;
    let rows = statement
        .query_map([seq], |row| {
            let kind: String = row.get(1)?;
            let kind = match kind.as_str() {
                WINDOW_PUT => WINDOW_PUT,
                WINDOW_DELETED => WINDOW_DELETED,
                _ => PREFERENCES_PUT,
            };
            Ok(Change { seq: unsigned(row.get(0)?), kind, window_id: row.get(2)?, revision: unsigned(row.get(3)?) })
        })
        .map_err(failed)?;
    rows.collect::<Result<_, _>>().map(Some).map_err(failed)
}

/// Runs `write` and journals it in one transaction.
fn mutate(
    db: &mut Connection,
    kind: &'static str,
    window_id: &str,
    now_ms: i64,
    write: impl FnOnce(&Connection) -> Result<u64, Fault>,
) -> Result<Written, Fault> {
    let tx = db.transaction().map_err(|err| write_failed("begin the app state write", err))?;
    let revision = write(&tx)?;
    let failed = |err| write_failed("append the app-state change", err);
    tx.execute(
        "INSERT INTO app_state_events (kind, window_id, revision, recorded_at) VALUES (?1, ?2, ?3, ?4)",
        params![kind, window_id, i64::try_from(revision).unwrap_or(i64::MAX), now_ms],
    )
    .map_err(failed)?;
    let seq = tx.last_insert_rowid();
    tx.execute(
        "DELETE FROM app_state_events WHERE seq NOT IN (SELECT seq FROM app_state_events ORDER BY seq DESC LIMIT ?1)",
        [JOURNAL_RETENTION],
    )
    .map_err(failed)?;
    tx.commit().map_err(|err| write_failed("commit the app state write", err))?;
    Ok(Written { revision, seq: unsigned(seq) })
}

fn window_revision(db: &Connection, window_id: &str) -> Result<Option<u64>, Error> {
    db.query_row("SELECT revision FROM app_windows WHERE window_id = ?1", [window_id], |row| row.get(0))
        .optional()
        .map(|found| found.map(unsigned))
        .map_err(|err| write_failed("read the app window revision", err))
}

fn check_window_id(window_id: &str) -> Result<(), Error> {
    match is_uuid(window_id) {
        true => Ok(()),
        false => Err(Error::new(Code::InvalidArgument, "window_id must be a UUID")),
    }
}

pub(super) fn put_window(db: &mut Connection, window_id: &str, expected: u64, layout: &[u8], now_ms: i64) -> Result<Written, Fault> {
    check_window_id(window_id)?;
    validate(layout, LAYOUT_MAX_BYTES, "the layout exceeds the size limit")?;
    mutate(db, WINDOW_PUT, window_id, now_ms, |tx| match window_revision(tx, window_id)? {
        Some(current) if current != expected => Err(Fault::Conflict(current)),
        Some(current) => {
            tx.execute(
                "UPDATE app_windows SET revision = revision + 1, layout = ?1, updated_at = ?2 WHERE window_id = ?3",
                params![layout, now_ms, window_id],
            )
            .map_err(|err| write_failed("update the app window", err))?;
            Ok(current + 1)
        }
        None if expected != 0 => Err(Fault::Conflict(0)),
        None => {
            let count: i64 = tx
                .query_row("SELECT COUNT(*) FROM app_windows", [], |row| row.get(0))
                .map_err(|err| write_failed("count the app windows", err))?;
            if count >= WINDOWS_MAX {
                return Err(Error::new(Code::AppStateTooManyWindows, "at most 16 windows can be saved").into());
            }
            tx.execute(
                "INSERT INTO app_windows (window_id, revision, layout, created_at, updated_at) VALUES (?1, 1, ?2, ?3, ?3)",
                params![window_id, layout, now_ms],
            )
            .map_err(|err| write_failed("insert the app window", err))?;
            Ok(1)
        }
    })
}

/// The journal keeps the revision the window had.
pub(super) fn delete_window(db: &mut Connection, window_id: &str, expected: u64, now_ms: i64) -> Result<Written, Fault> {
    check_window_id(window_id)?;
    mutate(db, WINDOW_DELETED, window_id, now_ms, |tx| match window_revision(tx, window_id)? {
        Some(current) if current == expected => {
            tx.execute("DELETE FROM app_windows WHERE window_id = ?1", [window_id])
                .map_err(|err| write_failed("delete the app window", err))?;
            Ok(current)
        }
        current => Err(Fault::Conflict(current.unwrap_or_default())),
    })
}

pub(super) fn put_preferences(db: &mut Connection, expected: u64, document: &[u8], now_ms: i64) -> Result<Written, Fault> {
    validate(document, PREFERENCES_MAX_BYTES, "the preferences exceed the size limit")?;
    mutate(db, PREFERENCES_PUT, "", now_ms, |tx| {
        let current: Option<u64> = tx
            .query_row("SELECT revision FROM app_preferences WHERE id = 1", [], |row| row.get(0))
            .optional()
            .map(|found| found.map(unsigned))
            .map_err(|err| write_failed("read the app preferences revision", err))?;
        match current {
            Some(current) if current != expected => Err(Fault::Conflict(current)),
            None if expected != 0 => Err(Fault::Conflict(0)),
            Some(current) => {
                tx.execute(
                    "UPDATE app_preferences SET revision = revision + 1, preferences = ?1, updated_at = ?2 WHERE id = 1",
                    params![document, now_ms],
                )
                .map_err(|err| write_failed("update the app preferences", err))?;
                Ok(current + 1)
            }
            None => {
                tx.execute(
                    "INSERT INTO app_preferences (id, revision, preferences, updated_at) VALUES (1, 1, ?1, ?2)",
                    params![document, now_ms],
                )
                .map_err(|err| write_failed("insert the app preferences", err))?;
                Ok(1)
            }
        }
    })
}
