//! Purpose: removes the stored secrets no connection names, which a save or delete that failed
//! half way leaves behind.
//! Owner: Database module (FUG-672).
//! Callers: the host at each unlock, and the delete of a damaged record.

use std::collections::HashSet;
use std::sync::Arc;

use fugue_platform::errcode::Error;
use fugue_secretstore::Owner;
use fugue_storage::db_error;

use crate::records::{Row, COLUMNS};
use crate::service::Database;

/// The most secrets one sweep removes; the rest wait for the next.
const MAX_SWEPT: usize = 1000;

impl Database {
    /// Removes the secrets of this module that no connection names. It runs between saves, never
    /// during one.
    pub async fn sweep_secrets(self: &Arc<Self>) -> Result<(), Error> {
        let this = Arc::clone(self);
        self.write(async move {
            this.require_unlocked()?;
            let _one = this.writes.lock().await;
            this.sweep().await
        })
        .await
    }

    /// The caller holds the writes lock.
    pub(crate) async fn sweep(&self) -> Result<(), Error> {
        let vault = self.parts.vault.clone();
        // The ids of the references, and the ids of the records that do not open.
        let (named, damaged) = self
            .db(move |conn| {
                let failed = |e| db_error("read database connections", e);
                let mut statement = conn.prepare(&format!("SELECT {COLUMNS} FROM database_connections")).map_err(failed)?;
                let rows = statement.query_map([], Row::read).map_err(failed)?;
                let (mut named, mut damaged) = (HashSet::new(), Vec::new());
                for row in rows {
                    let row = row.map_err(failed)?;
                    match row.open(&vault) {
                        Ok((_, body)) => named.extend([body.password_ref, body.key_password_ref]),
                        Err(_) => damaged.push(format!("database.{}.", row.id)),
                    }
                }
                Ok((named, damaged))
            })
            .await?;
        // A vault that locked meanwhile made every record look damaged.
        self.require_unlocked()?;
        let stored = self.parts.secrets.list_owned(Owner::Database).await?;
        let orphan = |name: &str, id: &str| !named.contains(id) && !damaged.iter().any(|prefix| name.starts_with(prefix));
        for secret in stored.iter().filter(|s| orphan(&s.name, &s.secret_id)).take(MAX_SWEPT) {
            self.delete_secret(&secret.secret_id).await;
        }
        Ok(())
    }
}
