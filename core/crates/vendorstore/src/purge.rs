//! Crypto-shred: the session key is zeroed and every record of the session removed, for good.
//! Backups and filesystem snapshots are outside its scope.

use fugue_platform::errcode::Error;
use fugue_storage::erase_log;
use fugue_storage::rusqlite::{Connection, TransactionBehavior};

use crate::error::{invalid, sql};
use crate::store::{Context, VendorStore};

const MAX_SESSION_ID_BYTES: usize = 128;

fn remove(conn: &mut Connection, context: &Context, session: &str, committing: &mut bool) -> Result<(), Error> {
    let failed = sql("purge the session");
    // Freed pages are overwritten; like the Go host, the connection keeps the setting.
    conn.execute_batch("PRAGMA secure_delete=ON").map_err(&failed)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(&failed)?;
    let now = context.now();
    tx.execute("INSERT INTO vendor_purges(session_id,requested_at) VALUES (?,?) ON CONFLICT DO NOTHING", [session, &now])
        .map_err(&failed)?;
    tx.execute(
        "UPDATE vendor_session_keys SET wrapped_key=zeroblob(length(wrapped_key)),shredded_at=? WHERE session_id=?",
        [&now, session],
    )
    .map_err(&failed)?;
    for statement in [
        "DELETE FROM vendor_transcript_items WHERE session_id=?",
        "DELETE FROM vendor_events WHERE session_id=?",
        "DELETE FROM vendor_turns WHERE session_id=?",
        "DELETE FROM vendor_payloads WHERE session_id=?",
        "DELETE FROM vendor_session_keys WHERE session_id=?",
        "DELETE FROM vendor_sessions WHERE session_id=?",
    ] {
        tx.execute(statement, [session]).map_err(&failed)?;
    }
    #[cfg(test)]
    context.probe.before_commit()?;
    *committing = true;
    tx.commit().map_err(&failed)?;
    // The wrapped key is shredded only once the log holds it no longer.
    erase_log(conn)
}

impl VendorStore {
    /// Permanently revokes the session's key and removes its records. No vault is needed.
    pub async fn purge_session(&self, session_id: &str) -> Result<(), Error> {
        if session_id.is_empty() || session_id.len() > MAX_SESSION_ID_BYTES {
            return Err(invalid("invalid session ID"));
        }
        let session = session_id.to_owned();
        self.run(move |conn, context| {
            context.purges.begin_purge(&session);
            let mut committing = false;
            let outcome = remove(conn, context, &session, &mut committing);
            // A commit that was tried, or a transaction that would not roll back, leaves the
            // outcome unknown: the barrier then stays up.
            context.purges.end_purge(&session, committing || !conn.is_autocommit());
            outcome
        })
        .await
    }
}
