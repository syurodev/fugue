//! The host incarnation in `exec_host`: which start of which host owns the data directory.

use std::time::SystemTime;

use fugue_platform::clock::{rfc3339_utc, Clock};
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::IdGenerator;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

use crate::error::db_error;

/// The record one start of the host wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostIncarnation {
    /// Goes up by one at each start.
    pub lock_generation: u64,
    /// This start's identifier.
    pub incarnation_id: String,
    /// When it started.
    pub acquired_at: SystemTime,
}

/// Records the next incarnation. Only called while the data directory lock is held.
pub(crate) fn acquire(conn: &mut Connection, clock: &dyn Clock, ids: &dyn IdGenerator) -> Result<HostIncarnation, Error> {
    let incarnation_id = ids.new_id().map_err(|err| Error::wrap(Code::Internal, "generate host incarnation id", err))?;
    let acquired_at = clock.now();
    let failed = |err| db_error("record the host incarnation", err);
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(failed)?;
    let current: Option<i64> =
        tx.query_row("SELECT lock_generation FROM exec_host WHERE singleton = 1", [], |row| row.get(0)).optional().map_err(failed)?;
    let next = current.unwrap_or(0).max(0).checked_add(1);
    let next = next.ok_or_else(|| Error::new(Code::FailedPrecondition, "host lock generation is exhausted"))?;
    tx.execute(
        "INSERT INTO exec_host (singleton, lock_generation, incarnation_id, acquired_at)
         VALUES (1, ?1, ?2, ?3)
         ON CONFLICT(singleton) DO UPDATE SET
           lock_generation = excluded.lock_generation,
           incarnation_id = excluded.incarnation_id,
           acquired_at = excluded.acquired_at",
        params![next, incarnation_id, rfc3339_utc(acquired_at)],
    )
    .map_err(failed)?;
    tx.commit().map_err(failed)?;
    Ok(HostIncarnation { lock_generation: next.unsigned_abs(), incarnation_id, acquired_at })
}
