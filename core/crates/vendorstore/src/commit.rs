//! A write of payloads in a transaction of its own, outside the group-commit writer: for records no event names.

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::Transaction;
use fugue_storage::rusqlite::{Connection, TransactionBehavior};
use fugue_vault::{Snapshot, State};

use crate::append;
use crate::error::{sql, Refusal};
use crate::payload;
use crate::store::Context;

/// Commits `tx` only while the vault is still in the unlocked epoch `under`, in which the caller accepted the write.
pub(crate) fn commit_under(context: &Context, under: &Snapshot, tx: Transaction<'_>, action: &'static str) -> Result<(), Error> {
    context.vault.with_unlocked(under, || tx.commit().map_err(sql(action))).map_err(payload::vault_failure)
}

/// Runs `records` in a transaction of its own, committed under the vault epoch it starts in. `action` names the
/// write in what a failure of the storage says.
pub(crate) fn write<T>(
    conn: &mut Connection,
    context: &Context,
    session: &str,
    action: &'static str,
    records: impl FnOnce(&Connection) -> Result<T, Error>,
) -> Result<T, Error> {
    let failed = sql(action);
    if context.purges.is_purged(session) {
        return Err(Refusal::Purged.error());
    }
    let epoch = context.vault.snapshot();
    if epoch.state != State::Unlocked {
        return Err(Refusal::VaultLocked.error());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
    append::reject_purged(&tx, session)?;
    let written = records(&tx)?;
    context.vault.with_unlocked(&epoch, || tx.commit().map_err(&failed)).map_err(payload::vault_failure)?;
    Ok(written)
}
