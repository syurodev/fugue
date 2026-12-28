//! Bytes the transcript keeps beside an item: sealed in pieces of at most one payload each, under the session's key.
//! They count against the session's total like every payload and go with its purge. No row points at them: the
//! item's sealed content names them.

use std::sync::Arc;

use fugue_platform::errcode::Error;
use fugue_storage::rusqlite::{Connection, OptionalExtension};
use fugue_vault::sealing::MAX_PAYLOAD_PLAINTEXT_BYTES;

use crate::commit;
use crate::error::{invalid, sql, Refusal};
use crate::payload;
use crate::store::{Context, VendorStore};

const TOTAL: &str = "SELECT payload_bytes FROM vendor_sessions WHERE session_id=?";

fn keep(
    conn: &Connection,
    context: &Context,
    session: &str,
    kind: &str,
    files: &[Arc<Vec<u8>>],
    budget: u64,
) -> Result<Vec<Vec<String>>, Error> {
    let total: Option<i64> = conn.query_row(TOTAL, [session], |row| row.get(0)).optional().map_err(sql("read the payload total"))?;
    let mut total = u64::try_from(total.ok_or_else(|| Refusal::SessionNotFound.error())?).map_err(|_| invalid("negative total"))?;
    let now = context.now();
    let mut kept = Vec::with_capacity(files.len());
    for file in files {
        let with_it = total.saturating_add(file.len() as u64);
        if with_it > budget {
            kept.push(Vec::new());
            continue;
        }
        total = with_it;
        let pieces = file.chunks(MAX_PAYLOAD_PLAINTEXT_BYTES);
        kept.push(pieces.map(|piece| payload::write(conn, context, session, kind, piece, &now)).collect::<Result<_, _>>()?);
    }
    Ok(kept)
}

impl VendorStore {
    /// Seals each of `files` under `kind` in one commit, while the session's stored total stays within `budget`, and
    /// returns the ids of each file's pieces in order: none for a file that did not fit. All or nothing is written,
    /// and nothing while the vault is locked.
    pub async fn keep_payloads(
        &self,
        session_id: &str,
        kind: &'static str,
        files: Vec<Arc<Vec<u8>>>,
        budget: u64,
    ) -> Result<Vec<Vec<String>>, Error> {
        let session = session_id.to_owned();
        self.run(move |conn, context| {
            commit::write(conn, context, &session, "keep the payloads", |tx| keep(tx, context, &session, kind, &files, budget))
        })
        .await
    }
}
