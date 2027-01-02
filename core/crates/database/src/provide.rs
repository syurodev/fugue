//! Providing short-lived secrets for `save_mode NEVER` connections.

use std::time::SystemTime;

use fugue_platform::errcode::{Code, Error};

use crate::memory::Slot;
use crate::model::{Auth, SaveMode, Secrets, MAX_SECRET_BYTES};
use crate::service::{locked, Database};
use crate::validate::invalid;

impl Database {
    /// Hands the secrets of a `NEVER` connection to its next connection attempt. When
    /// `expected_updated_at` is given, it must match the stored record's `updated_at` under the
    /// write lock; otherwise the call fails with `database.connection_changed` and keeps neither
    /// secret.
    pub async fn provide_secret(
        &self,
        id: &str,
        workspace_id: &str,
        secrets: Secrets,
        expected_updated_at: Option<SystemTime>,
    ) -> Result<(), Error> {
        let (password, key_password) = (secrets.password, secrets.key_password);
        let lengths = [password.reveal().len(), key_password.reveal().len()];
        if lengths == [0, 0] || lengths.iter().any(|length| *length > MAX_SECRET_BYTES) {
            return Err(invalid("a secret must be between 1 and 4096 bytes"));
        }
        let _admitted = self.admit()?;
        let epoch = self.require_unlocked()?;
        // Not beside a save, which may be moving the connection elsewhere.
        let _one = self.writes.lock().await;
        let (c, _) = self.load(id, workspace_id).await?;
        if expected_updated_at.is_some_and(|expected| c.updated_at != expected) {
            return Err(Error::new(Code::DatabaseConnectionChanged, "the database connection changed"));
        }
        if c.save_mode != SaveMode::Never || c.auth == Auth::None {
            return Err(invalid("only a connection with save_mode NEVER takes a provided secret"));
        }
        let held = [&password, &key_password].into_iter().filter(|secret| !secret.is_empty()).cloned().collect();
        self.parts.host.secrets_held(held).await;
        // Under the epoch of the check: a lock since then keeps nothing, and what a later unlock
        // holds is not touched.
        let kept = self.parts.vault.with_unlocked(&epoch, || {
            self.memory.provide(id, Slot::Password, password, self.parts.clock.as_ref());
            self.memory.provide(id, Slot::KeyPassword, key_password, self.parts.clock.as_ref());
            Ok(())
        });
        kept.map_err(|_| locked())?;
        self.purger.arm(&self.memory, &self.parts.clock);
        Ok(())
    }
}
