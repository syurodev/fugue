//! One-time export grants keyed by SHA-256 hash of their hex token.
//!
//! Raw tokens are never stored. Missing, expired, and foreign grants all return
//! `database.export_grant_invalid` so callers cannot distinguish them.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::errcode::{Code, Error};
use sha2::{Digest, Sha256};

use crate::export::{resolve_export_path, ExportGrant, ExportGrantInput};
use crate::model::Engine;
use crate::service::{locked, Database};
use crate::session::session_unimplemented;

/// How long a save-dialog export grant remains valid.
pub const EXPORT_GRANT_TTL: Duration = Duration::from_secs(120);
/// Maximum number of live export grants held at once.
pub const MAX_EXPORT_GRANTS: usize = 64;
const GRANT_TOKEN_BYTES: usize = 32;

pub(crate) struct StoredGrant {
    pub(crate) path: String,
    session_id: String,
    workspace_id: String,
    owner: String,
    expires: SystemTime,
    pub(crate) overwrite_allowed: bool,
}

#[derive(Default)]
pub(crate) struct ExportGrants {
    map: Mutex<HashMap<[u8; 32], StoredGrant>>,
}

fn token_key(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn err_grant_invalid() -> Error {
    Error::new(Code::DatabaseExportGrantInvalid, "the export grant is not valid")
}

fn same_text(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

impl ExportGrants {
    pub(crate) fn add(&self, key: [u8; 32], grant: StoredGrant, now: SystemTime) -> bool {
        let mut map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, old| now < old.expires);
        if map.len() >= MAX_EXPORT_GRANTS {
            return false;
        }
        map.insert(key, grant);
        true
    }

    /// Removes and returns the grant if it exists, has not expired, and matches `owner`,
    /// `session_id`, and `workspace_id`. A foreign caller leaves the real grant intact.
    pub(crate) fn take_matching(
        &self,
        token: &str,
        owner: &str,
        session_id: &str,
        workspace_id: &str,
        now: SystemTime,
    ) -> Result<StoredGrant, Error> {
        let key = token_key(token);
        let mut map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(g) = map.get(&key) else {
            return Err(err_grant_invalid());
        };
        if now >= g.expires {
            map.remove(&key);
            return Err(err_grant_invalid());
        }
        if !same_text(&g.owner, owner) || !same_text(&g.session_id, session_id) || !same_text(&g.workspace_id, workspace_id) {
            return Err(err_grant_invalid());
        }
        map.remove(&key).ok_or_else(err_grant_invalid)
    }

    pub(crate) fn remove_owner(&self, owner: &str) {
        self.map.lock().unwrap_or_else(PoisonError::into_inner).retain(|_, g| g.owner != owner);
    }

    pub(crate) fn clear(&self) {
        self.map.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    #[cfg(test)]
    pub(crate) fn live_count(&self) -> usize {
        self.map.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

impl Database {
    /// Registers the path returned by the main process's save dialog as a one-time export grant
    /// bound to the calling host connection, session, and workspace.
    pub async fn register_export_grant(&self, input: ExportGrantInput) -> Result<ExportGrant, Error> {
        self.require_open()?;
        let epoch = self.require_unlocked()?;
        if input.owner.is_empty() {
            return Err(Error::new(Code::InvalidArgument, "an export grant needs a connection"));
        }
        self.reclaim_session(&input.session_id, &input.workspace_id, &input.owner).await;
        let (_handle, conn) = self.resolve_session(&input.session_id, &input.workspace_id).await?;
        if conn.engine != Engine::Postgres {
            return Err(session_unimplemented("MySQL export is not yet implemented"));
        }
        let path = input.path.clone();
        let exists = tokio::task::spawn_blocking(move || resolve_export_path(&path).map(|t| t.exists))
            .await
            .map_err(|_| Error::new(Code::Internal, "check the export path"))??;
        let mut raw = [0u8; GRANT_TOKEN_BYTES];
        self.parts.random.fill(&mut raw).map_err(|err| Error::wrap(Code::Internal, "create an export grant", err))?;
        let token = hex_encode(&raw);
        let now = self.parts.clock.now();
        let expires_at = now + EXPORT_GRANT_TTL;
        let stored = StoredGrant {
            path: input.path,
            session_id: input.session_id,
            workspace_id: input.workspace_id,
            owner: input.owner,
            expires: expires_at,
            overwrite_allowed: input.overwrite_allowed,
        };
        let key = token_key(&token);
        let stored_ok = self.parts.vault.with_unlocked(&epoch, || Ok(self.grants.add(key, stored, now))).map_err(|_| locked())?;
        if !stored_ok {
            return Err(Error::new(Code::FailedPrecondition, "too many export grants are waiting"));
        }
        Ok(ExportGrant { token, expires_at, exists })
    }
}
