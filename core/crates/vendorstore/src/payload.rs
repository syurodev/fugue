//! Sealed payloads and the session keys that seal them.

use std::fmt::Write;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_storage::rusqlite::{params, Connection, OptionalExtension};
use fugue_vault::sealing::{
    generate_session_key, open_payload, seal_payload, unwrap_session_key, PayloadBinding, MAX_PAYLOAD_PLAINTEXT_BYTES,
    MAX_SESSION_PAYLOAD_TOTAL_BYTES,
};

use crate::error::{invalid, refusal_of, sql, unavailable, Refusal};
use crate::statement;
use crate::store::Context;

const KEY_RECORD: &str = "vendor.session_key";
const PAYLOAD_RECORD: &str = "vendor.payload";
const KEY_ID: &str = "v1";

pub(crate) const SESSION_KEY: &str = "SELECT wrapped_key FROM vendor_session_keys WHERE session_id=?";
pub(crate) const INSERT_KEY: &str = "INSERT INTO vendor_session_keys(session_id,key_id,wrapped_key,created_at) VALUES (?,'v1',?,?)";
pub(crate) const INSERT_PAYLOAD: &str =
    "INSERT INTO vendor_payloads(payload_id,session_id,kind,key_id,size,envelope) VALUES (?,?,?,'v1',?,?)";
pub(crate) const RESERVE: &str = "UPDATE vendor_sessions SET payload_bytes=payload_bytes+? WHERE session_id=? AND payload_bytes <= ?";
const SESSION_EXISTS: &str = "SELECT 1 FROM vendor_sessions WHERE session_id=?";

/// Seals `data` under the session's key, drawing one for the first payload, and returns the new
/// payload's ID.
pub(crate) fn write(conn: &Connection, context: &Context, session: &str, kind: &str, data: &[u8], now: &str) -> Result<String, Error> {
    let mut bytes = [0; 16];
    context.random.as_ref().fill(&mut bytes).map_err(unavailable)?;
    let mut id = String::with_capacity(2 * bytes.len());
    // Writing to a String cannot fail.
    for byte in bytes {
        let _ = write!(id, "{byte:02x}");
    }
    write_as(conn, context, session, &id, kind, data, now)?;
    Ok(id)
}

/// [`write`] under an identifier the caller chose; it must be unused.
pub(crate) fn write_as(
    conn: &Connection,
    context: &Context,
    session: &str,
    id: &str,
    kind: &str,
    data: &[u8],
    now: &str,
) -> Result<(), Error> {
    if data.len() > MAX_PAYLOAD_PLAINTEXT_BYTES {
        return Err(invalid("payload limit exceeded"));
    }
    reserve(conn, session, data.len() as i64)?;
    let envelope = seal(conn, context, session, id, kind, data, now)?;
    statement::execute(conn, INSERT_PAYLOAD, params![id, session, kind, data.len() as i64, envelope]).map_err(sql("store the payload"))?;
    Ok(())
}

/// The sealed bytes of a payload `id` of the session, drawing the session's key for the first
/// one. Nothing but that key is stored.
pub(crate) fn seal(
    conn: &Connection,
    context: &Context,
    session: &str,
    id: &str,
    kind: &str,
    data: &[u8],
    now: &str,
) -> Result<Vec<u8>, Error> {
    let wrapped: Option<Vec<u8>> =
        statement::query_row(conn, SESSION_KEY, [session], |row| row.get(0)).optional().map_err(sql("read the session key"))?;
    #[cfg(test)]
    context.probe.before_key_use();
    let random = context.random.as_ref();
    let key = match wrapped {
        Some(wrapped) => unwrap_session_key(&context.vault, KEY_RECORD, session, KEY_ID, &wrapped).map_err(vault_failure)?,
        None => {
            let (key, candidate) = generate_session_key(&context.vault, random, KEY_RECORD, session, KEY_ID).map_err(vault_failure)?;
            statement::execute(conn, INSERT_KEY, params![session, candidate.wrapped_key, now]).map_err(sql("store the session key"))?;
            key
        }
    };
    seal_payload(random, binding(session, id, kind, KEY_ID), key.reveal(), data).map_err(unavailable)
}

/// Stores bytes [`seal`] made, which needs no unlocked vault.
pub(crate) fn store_sealed(conn: &Connection, session: &str, id: &str, kind: &str, size: usize, envelope: &[u8]) -> Result<(), Error> {
    reserve(conn, session, size as i64)?;
    statement::execute(conn, INSERT_PAYLOAD, params![id, session, kind, size as i64, envelope]).map_err(sql("store the payload"))?;
    Ok(())
}

/// The vault reports a lock, and nothing else here, as a failed precondition: that is told as what
/// it is, and every other failure as it is.
pub(crate) fn vault_failure(err: Error) -> Error {
    if refusal_of(&err).is_none() && err.code() == Code::FailedPrecondition {
        unavailable(Refusal::VaultLocked.error())
    } else {
        unavailable(err)
    }
}

fn binding<'a>(session: &'a str, payload_id: &'a str, kind: &'a str, key_id: &'a str) -> PayloadBinding<'a> {
    PayloadBinding { record_type: PAYLOAD_RECORD, session_id: session, payload_id, kind, key_id }
}

/// Counts the bytes against the session's total.
fn reserve(conn: &Connection, session: &str, size: i64) -> Result<(), Error> {
    // Subtraction keeps the guarded addition within the signed integer range.
    let room = MAX_SESSION_PAYLOAD_TOTAL_BYTES as i64 - size;
    let changed = statement::execute(conn, RESERVE, params![size, session, room]).map_err(sql("reserve the payload"))?;
    if changed != 0 {
        return Ok(());
    }
    let exists = statement::query_row(conn, SESSION_EXISTS, [session], |_| Ok(())).optional().map_err(sql("reserve the payload"))?;
    Err(match exists {
        None => Refusal::SessionNotFound,
        Some(()) => Refusal::PayloadLimit,
    }
    .error())
}

/// Authenticates and decrypts a payload. The plaintext is released only if the vault is still in
/// the epoch it was read under and the session is not being purged.
pub(crate) fn read(conn: &Connection, context: &Context, session: &str, id: &str) -> Result<Secret<Vec<u8>>, Error> {
    let epoch = context.vault.snapshot();
    if epoch.state != fugue_vault::State::Unlocked {
        return Err(Refusal::VaultLocked.error());
    }
    let (kind, key_id, envelope, wrapped): (String, String, Vec<u8>, Vec<u8>) = conn
        .query_row(
            "SELECT p.kind,p.key_id,p.envelope,k.wrapped_key
             FROM vendor_payloads p
             JOIN vendor_session_keys k ON k.session_id=p.session_id AND k.key_id=p.key_id
             WHERE p.session_id=? AND p.payload_id=?
                 AND NOT EXISTS (SELECT 1 FROM vendor_purges WHERE session_id=p.session_id)",
            [session, id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .map_err(sql("read the payload"))?;
    #[cfg(test)]
    context.probe.before_key_use();
    let opened = || {
        let key = unwrap_session_key(&context.vault, KEY_RECORD, session, &key_id, &wrapped)?;
        let plaintext = open_payload(binding(session, id, &kind, &key_id), key.reveal(), &envelope)?;
        context.vault.with_unlocked(&epoch, || match context.purges.is_purged(session) {
            true => Err(Refusal::Purged.error()),
            false => Ok(()),
        })?;
        Ok(plaintext)
    };
    opened().map_err(vault_failure)
}
