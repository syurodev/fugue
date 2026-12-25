//! The durable record of which command ids were handed to a vendor, so that one is delivered at
//! most once, also across a restart (FUG-612).
//!
//! It needs no schema of its own: a claim is a sealed payload whose identifier is derived from the
//! command, so the primary key of `vendor_payloads` holds one per command across all sessions. A
//! second payload marks the delivery as recorded. No event refers to either, so neither host's
//! journal or transcript reads them, and a purge removes them with the session.

use fugue_platform::errcode::Error;
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use fugue_vault::State;

use crate::append;
use crate::error::{invalid, sql, Refusal};
use crate::payload;
use crate::store::{Context, VendorStore};

/// The payload kind of both records.
const KIND: &str = "command";
const CLAIM: &str = "command:";
const DELIVERED: &str = "command-delivered:";
/// A caller names a command by a digest of its identifier, in lower-case hex.
const KEY_BYTES: usize = 64;

const OWNER: &str = "SELECT session_id FROM vendor_payloads WHERE payload_id=?";

/// What is stored about one command.
#[derive(Debug)]
pub struct CommandClaim {
    /// The session the command was claimed for.
    pub session_id: String,
    /// The bytes the claim was made with: a digest of the command.
    pub digest: Secret<Vec<u8>>,
    /// The delivery and its record both happened.
    pub delivered: bool,
}

fn check_key(key: &str) -> Result<(), Error> {
    let hex = key.len() == KEY_BYTES && key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if hex {
        Ok(())
    } else {
        Err(invalid("invalid command key"))
    }
}

fn owner(conn: &Connection, id: &str) -> Result<Option<String>, Error> {
    conn.query_row(OWNER, [id], |row| row.get(0)).optional().map_err(sql("read the command claim"))
}

fn read(conn: &Connection, context: &Context, key: &str) -> Result<Option<CommandClaim>, Error> {
    let claim = format!("{CLAIM}{key}");
    let Some(session_id) = owner(conn, &claim)? else { return Ok(None) };
    let digest = payload::read(conn, context, &session_id, &claim)?;
    let delivered = owner(conn, &format!("{DELIVERED}{key}"))?.is_some();
    Ok(Some(CommandClaim { session_id, digest, delivered }))
}

/// Writes one record in a transaction of its own, under the vault epoch it starts in.
fn write(conn: &mut Connection, context: &Context, session: &str, id: &str, data: &[u8]) -> Result<(), Error> {
    let failed = sql("record the command");
    if context.purges.is_purged(session) {
        return Err(Refusal::Purged.error());
    }
    let epoch = context.vault.snapshot();
    if epoch.state != State::Unlocked {
        return Err(Refusal::VaultLocked.error());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
    append::reject_purged(&tx, session)?;
    if owner(&tx, id)?.is_some() {
        return Err(Refusal::CommandClaimed.error());
    }
    payload::write_as(&tx, context, session, id, KIND, data, &context.now())?;
    context.vault.with_unlocked(&epoch, || tx.commit().map_err(&failed)).map_err(payload::vault_failure)
}

impl VendorStore {
    /// The claim of the command named `key`, if any. Reading it needs the unlocked vault.
    pub async fn command_claim(&self, key: &str) -> Result<Option<CommandClaim>, Error> {
        check_key(key)?;
        let key = key.to_owned();
        self.run(move |conn, context| read(conn, context, &key)).await
    }

    /// Records, durably, that the command is about to be handed to a vendor. It fails with
    /// [`Refusal::CommandClaimed`] when the command was claimed before, for any session.
    pub async fn claim_command(&self, session_id: &str, key: &str, digest: Vec<u8>) -> Result<(), Error> {
        check_key(key)?;
        let (session, id) = (session_id.to_owned(), format!("{CLAIM}{key}"));
        self.run(move |conn, context| write(conn, context, &session, &id, &digest)).await
    }

    /// Records that the claimed command was delivered and its message stored.
    pub async fn command_delivered(&self, session_id: &str, key: &str) -> Result<(), Error> {
        check_key(key)?;
        let (session, id) = (session_id.to_owned(), format!("{DELIVERED}{key}"));
        self.run(move |conn, context| write(conn, context, &session, &id, b"delivered")).await
    }
}
