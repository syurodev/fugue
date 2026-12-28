//! The durable record of which command ids were handed to a vendor, so that one is delivered at
//! most once, also across a restart (FUG-612).
//!
//! It needs no schema of its own: a claim is a sealed payload whose identifier is derived from the
//! command, so the primary key of `vendor_payloads` holds one per command across all sessions. A
//! second payload marks the delivery as recorded. No event refers to either, so neither host's
//! journal or transcript reads them, and a purge removes them with the session.
//!
//! A claim whose message provably never reached the vendor is released. Payloads are never
//! deleted, so the release is a record too, and the next claim of the command takes the next
//! identifier. Its bytes are sealed with the claim: releasing needs no unlocked vault.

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
const RELEASED: &str = "command-released:";
const RELEASE_DATA: &[u8] = b"released";
/// The claims one command may have: each one released leaves its records behind.
const ATTEMPTS: u32 = 32;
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
    /// The claim was released: nothing reached the vendor, and the command may be claimed again.
    pub released: bool,
}

/// What releases one claim, sealed when it was made.
#[derive(Debug)]
pub struct Release {
    session: String,
    id: String,
    envelope: Vec<u8>,
}

/// The newest claim of a command.
struct Newest {
    attempt: u32,
    session_id: String,
    released: bool,
}

/// The part of the record identifiers that names one claim of `key`.
fn name(key: &str, attempt: u32) -> String {
    if attempt == 0 {
        key.to_owned()
    } else {
        format!("{key}+{attempt}")
    }
}

fn newest(conn: &Connection, key: &str) -> Result<Option<Newest>, Error> {
    let mut found = None;
    for attempt in 0..ATTEMPTS {
        let name = name(key, attempt);
        let Some(session_id) = owner(conn, &format!("{CLAIM}{name}"))? else { break };
        let released = owner(conn, &format!("{RELEASED}{name}"))?.is_some();
        found = Some(Newest { attempt, session_id, released });
    }
    Ok(found)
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
    let Some(newest) = newest(conn, key)? else { return Ok(None) };
    let digest = payload::read(conn, context, &newest.session_id, &format!("{CLAIM}{}", name(key, newest.attempt)))?;
    let delivered = owner(conn, &format!("{DELIVERED}{key}"))?.is_some();
    Ok(Some(CommandClaim { session_id: newest.session_id, digest, delivered, released: newest.released }))
}

/// Writes in a transaction of its own, under the vault epoch it starts in.
pub(crate) fn write<T>(
    conn: &mut Connection,
    context: &Context,
    session: &str,
    records: impl FnOnce(&Connection) -> Result<T, Error>,
) -> Result<T, Error> {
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
    let written = records(&tx)?;
    context.vault.with_unlocked(&epoch, || tx.commit().map_err(&failed)).map_err(payload::vault_failure)?;
    Ok(written)
}

fn record(conn: &Connection, context: &Context, session: &str, id: &str, data: &[u8]) -> Result<(), Error> {
    if owner(conn, id)?.is_some() {
        return Err(Refusal::CommandClaimed.error());
    }
    payload::write_as(conn, context, session, id, KIND, data, &context.now())
}

fn claim(conn: &Connection, context: &Context, session: &str, key: &str, digest: &[u8]) -> Result<Release, Error> {
    let attempt = match newest(conn, key)? {
        None => 0,
        Some(newest) if newest.released && newest.attempt + 1 < ATTEMPTS => newest.attempt + 1,
        Some(_) => return Err(Refusal::CommandClaimed.error()),
    };
    let name = name(key, attempt);
    record(conn, context, session, &format!("{CLAIM}{name}"), digest)?;
    let id = format!("{RELEASED}{name}");
    // Counted now, so that a session that filled up meanwhile can still release the claim.
    payload::reserve(conn, session, RELEASE_DATA.len() as i64)?;
    let envelope = payload::seal(conn, context, session, &id, KIND, RELEASE_DATA, &context.now())?;
    Ok(Release { session: session.to_owned(), id, envelope })
}

impl VendorStore {
    /// The claim of the command named `key`, if any. Reading it needs the unlocked vault.
    pub async fn command_claim(&self, key: &str) -> Result<Option<CommandClaim>, Error> {
        check_key(key)?;
        let key = key.to_owned();
        self.run(move |conn, context| read(conn, context, &key)).await
    }

    /// Records, durably, that the command is about to be handed to a vendor. It fails with
    /// [`Refusal::CommandClaimed`] when the command is claimed already, for any session.
    pub async fn claim_command(&self, session_id: &str, key: &str, digest: Vec<u8>) -> Result<Release, Error> {
        check_key(key)?;
        let (session, key) = (session_id.to_owned(), key.to_owned());
        self.run(move |conn, context| write(conn, context, &session, |tx| claim(tx, context, &session, &key, &digest))).await
    }

    /// Releases a claim whose message never reached the vendor, also while the vault is locked.
    pub async fn release_command(&self, release: Release) -> Result<(), Error> {
        self.run(move |conn, context| {
            let failed = sql("release the command");
            if context.purges.is_purged(&release.session) {
                return Err(Refusal::Purged.error());
            }
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
            append::reject_purged(&tx, &release.session)?;
            payload::store_reserved(&tx, &release.session, &release.id, KIND, RELEASE_DATA.len(), &release.envelope)?;
            tx.commit().map_err(&failed)
        })
        .await
    }

    /// Records that the claimed command was delivered and its message stored.
    pub async fn command_delivered(&self, session_id: &str, key: &str) -> Result<(), Error> {
        check_key(key)?;
        let (session, id) = (session_id.to_owned(), format!("{DELIVERED}{key}"));
        self.run(move |conn, context| write(conn, context, &session, |tx| record(tx, context, &session, &id, b"delivered"))).await
    }
}
