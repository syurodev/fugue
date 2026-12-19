//! The vault and the secret store over the Host API (FUG-400): the plain values the UI receives, the secret
//! text types, their mapping from the protobuf messages and the typed calls of `VaultService` and
//! `SecretService`. Ported from `desktop/src/renderer/data/vaultActions.ts`. The wording of an error is the
//! store's job: this file reduces a failure to a code and a wait.
//!
//! Secret material (a passphrase, a recovery key, a secret value) is a `SecretText`: no `Clone`, a `Debug`
//! that prints nothing, overwritten when dropped. It is moved into the request, and a drop guard overwrites
//! the request's field when the call ends or its task is dropped. The generated `Debug` of every message that
//! carries one is replaced by a redacted one (`build.rs` skips it).

use zeroize::{Zeroize, Zeroizing};

use super::client::HostClient;
use super::error::LinkError;
use super::methods::{
    DELETE_SECRET_RPC, LIST_SECRETS_RPC, PUT_SECRET_RPC, VAULT_GET_STATUS_RPC, VAULT_LOCK_RPC, VAULT_SETUP_RPC, VAULT_UNLOCK_RPC,
    VAULT_UNLOCK_WITH_RECOVERY_RPC,
};
use super::pb::secrets as secrets_pb;
use super::pb::vault as pb;

/// The vault's states as the host names them; anything else is `Unknown` and fails closed.
pub const STATE_NOT_CONFIGURED: &str = "not_configured";
pub const STATE_LOCKED: &str = "locked";
pub const STATE_UNLOCKED: &str = "unlocked";

/// The vault lifecycle as the host reported it. It never carries a secret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultStatus {
    pub state: String,
    pub revision: u64,
    pub incarnation: String,
    /// The wait after too many failed unlocks; 0 when none.
    pub retry_after_seconds: u64,
}

impl From<Option<pb::VaultStatus>> for VaultStatus {
    fn from(status: Option<pb::VaultStatus>) -> Self {
        let s = status.unwrap_or_default();
        Self {
            state: s.state,
            revision: s.revision,
            incarnation: s.incarnation,
            retry_after_seconds: u64::try_from(s.retry_after_seconds).unwrap_or(0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SecretScope {
    #[default]
    Global,
    Workspace,
}

/// One stored secret's metadata. The host never sends a value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Secret {
    pub secret_id: String,
    pub scope: SecretScope,
    pub scope_id: String,
    pub name: String,
    pub description: String,
    /// Epoch milliseconds, 0 when the host sent none.
    pub updated_at_ms: i64,
}

impl From<secrets_pb::SecretMeta> for Secret {
    fn from(m: secrets_pb::SecretMeta) -> Self {
        let scope =
            if m.scope_kind == secrets_pb::SecretScopeKind::Workspace as i32 { SecretScope::Workspace } else { SecretScope::Global };
        let updated_at_ms = m.updated_at.map_or(0, |t| t.seconds.saturating_mul(1000).saturating_add(i64::from(t.nanos / 1_000_000)));
        Self { secret_id: m.secret_id, scope, scope_id: m.scope_id, name: m.name, description: m.description, updated_at_ms }
    }
}

/// Text that must not outlive its use: a passphrase, a recovery key typed to unlock, a secret value. It has
/// no `Clone` and no `Debug` text, and it is overwritten when dropped.
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    /// Takes the typed text as it is: a passphrase is not trimmed.
    pub fn new(text: String) -> Self {
        Self(Zeroizing::new(text))
    }

    /// Builds the text from the pieces of a borrowed buffer (a rope's chunks), so the only copy is this one:
    /// the capacity is reserved up front and no intermediate `String` is made.
    pub fn from_chunks<'a>(len_bytes: usize, chunks: impl Iterator<Item = &'a str>) -> Self {
        let mut text = Zeroizing::new(String::with_capacity(len_bytes));
        for chunk in chunks {
            text.push_str(chunk);
        }
        Self(text)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether two typed texts are the same: the "confirm passphrase" convenience, which sends nothing.
    pub fn matches(&self, other: &Self) -> bool {
        *self.0 == *other.0
    }

    /// Moves the text out as the bytes of a request, without a copy; the guard overwrites them.
    pub(crate) fn into_bytes(mut self) -> Vec<u8> {
        std::mem::take(&mut *self.0).into_bytes()
    }
}

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretText(redacted)")
    }
}

/// The recovery key a setup returns, shown once. Overwritten when dropped, and never printed.
pub struct RecoveryKey(Zeroizing<String>);

impl RecoveryKey {
    /// Takes the key's bytes without a copy. Bytes that are not UTF-8 are overwritten and read as no key.
    fn from_bytes(mut bytes: Vec<u8>) -> Option<Self> {
        match String::from_utf8(std::mem::take(&mut bytes)) {
            Ok(text) if !text.is_empty() => Some(Self(Zeroizing::new(text))),
            Ok(_) => None,
            Err(error) => {
                error.into_bytes().zeroize();
                None
            }
        }
    }

    /// A key for another crate's tests, which cannot build one from wire bytes.
    #[doc(hidden)]
    pub fn for_test(text: &str) -> Option<Self> {
        Self::from_bytes(text.as_bytes().to_vec())
    }

    /// The text to draw. It is the only way to read the key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryKey(redacted)")
    }
}

/// A secret to store or to replace. Its value is moved into the request.
#[derive(Debug)]
pub struct NewSecret {
    pub scope: SecretScope,
    pub scope_id: String,
    pub name: String,
    pub description: String,
    pub value: SecretText,
}

/// Why a vault or secret call failed: the host's public code, else the Connect code, `unavailable` for a lost
/// connection, empty for anything else; and the wait the host asked for. The host's message is never kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VaultFailure {
    pub code: String,
    pub retry_after_seconds: u64,
}

impl VaultFailure {
    pub fn code(code: &str) -> Self {
        Self { code: code.to_owned(), retry_after_seconds: 0 }
    }
}

impl From<LinkError> for VaultFailure {
    fn from(error: LinkError) -> Self {
        match error {
            LinkError::Unavailable => Self::code("unavailable"),
            LinkError::Refused(host) => Self {
                code: host.public_code().map_or_else(|| host.code.clone(), str::to_owned),
                retry_after_seconds: host.retry_after_seconds(),
            },
            LinkError::RequestTooLarge(_) => Self::code("request_too_large"),
            _ => Self::default(),
        }
    }
}

/// What a successful setup returns: the new state and the key, once. `key` is `None` when the host sent
/// none the client can show, which the store words as a failure.
#[derive(Debug)]
pub struct SetupOutcome {
    pub status: VaultStatus,
    pub key: Option<RecoveryKey>,
}

/// A change to the vault, from a topic signal's re-read or from an answer to a call. Every answer that holds
/// a status or the secret list carries `seq`: a number taken when its call was started, rising across all
/// calls, so a late answer to an older call can be told from a newer one and dropped.
#[derive(Debug)]
pub enum VaultUpdate {
    Status { seq: u64, result: Result<VaultStatus, VaultFailure> },
    Secrets { seq: u64, result: Result<Vec<Secret>, VaultFailure> },
    SetupDone { seq: u64, result: Result<SetupOutcome, VaultFailure> },
    Unlocked { recovery: bool, seq: u64, result: Result<VaultStatus, VaultFailure> },
    Locked { seq: u64, result: Result<VaultStatus, VaultFailure> },
    SecretPut(Result<Secret, VaultFailure>),
    SecretDeleted { secret_id: String, result: Result<(), VaultFailure> },
}

/// A request that holds a secret: the field is overwritten, wherever the request is dropped.
pub(crate) trait Wipe {
    fn wipe(&mut self);
}

impl Wipe for pb::SetupRequest {
    fn wipe(&mut self) {
        self.passphrase.zeroize();
    }
}

impl Wipe for pb::UnlockRequest {
    fn wipe(&mut self) {
        self.passphrase.zeroize();
    }
}

impl Wipe for pb::UnlockWithRecoveryRequest {
    fn wipe(&mut self) {
        self.recovery_key.zeroize();
    }
}

impl Wipe for secrets_pb::PutSecretRequest {
    fn wipe(&mut self) {
        self.value.zeroize();
    }
}

/// Overwrites the secret of a request when it is dropped, also when the task that holds it is dropped midway.
pub(crate) struct WipeOnDrop<T: Wipe>(pub(crate) T);

impl<T: Wipe> Drop for WipeOnDrop<T> {
    fn drop(&mut self) {
        self.0.wipe();
    }
}

macro_rules! redacted_debug {
    ($ty:ty, $name:literal, $($field:ident),*) => {
        impl std::fmt::Debug for $ty {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct($name)$(.field(stringify!($field), &self.$field))*.finish_non_exhaustive()
            }
        }
    };
}

// What the generated messages would print is replaced by the fields that are not secret.
redacted_debug!(pb::SetupRequest, "SetupRequest",);
redacted_debug!(pb::UnlockRequest, "UnlockRequest",);
redacted_debug!(pb::UnlockWithRecoveryRequest, "UnlockWithRecoveryRequest",);
redacted_debug!(pb::SetupResponse, "SetupResponse", status);
redacted_debug!(secrets_pb::PutSecretRequest, "PutSecretRequest", command_id, scope_kind, scope_id, name, description);

fn scope_kind(scope: SecretScope) -> i32 {
    match scope {
        SecretScope::Global => secrets_pb::SecretScopeKind::Global as i32,
        SecretScope::Workspace => secrets_pb::SecretScopeKind::Workspace as i32,
    }
}

impl HostClient {
    pub async fn vault_status(&self) -> Result<VaultStatus, LinkError> {
        Ok(self.unary(&VAULT_GET_STATUS_RPC, &pb::GetStatusRequest {}).await?.status.into())
    }

    /// Creates the vault. The passphrase moves into the request; the recovery key moves out of the answer.
    pub async fn vault_setup(&self, passphrase: SecretText) -> Result<SetupOutcome, LinkError> {
        let request = WipeOnDrop(pb::SetupRequest { passphrase: passphrase.into_bytes() });
        let mut response = self.unary(&VAULT_SETUP_RPC, &request.0).await?;
        let key = RecoveryKey::from_bytes(std::mem::take(&mut response.recovery_key));
        Ok(SetupOutcome { status: response.status.take().into(), key })
    }

    pub async fn vault_unlock(&self, passphrase: SecretText) -> Result<VaultStatus, LinkError> {
        let request = WipeOnDrop(pb::UnlockRequest { passphrase: passphrase.into_bytes() });
        Ok(self.unary(&VAULT_UNLOCK_RPC, &request.0).await?.status.into())
    }

    pub async fn vault_unlock_with_recovery(&self, key: SecretText) -> Result<VaultStatus, LinkError> {
        let request = WipeOnDrop(pb::UnlockWithRecoveryRequest { recovery_key: key.into_bytes() });
        Ok(self.unary(&VAULT_UNLOCK_WITH_RECOVERY_RPC, &request.0).await?.status.into())
    }

    pub async fn vault_lock(&self) -> Result<VaultStatus, LinkError> {
        Ok(self.unary(&VAULT_LOCK_RPC, &pb::LockRequest {}).await?.status.into())
    }

    /// The names and metadata of every secret, global and of every workspace. Readable while locked.
    pub async fn list_secrets(&self) -> Result<Vec<Secret>, LinkError> {
        let request =
            secrets_pb::ListSecretsRequest { scope_kind: secrets_pb::SecretScopeKind::Unspecified as i32, scope_id: String::new() };
        let response = self.unary(&LIST_SECRETS_RPC, &request).await?;
        Ok(response.secrets.into_iter().map(Secret::from).collect())
    }

    pub async fn put_secret(&self, command_id: &str, secret: NewSecret) -> Result<Secret, LinkError> {
        let request = WipeOnDrop(secrets_pb::PutSecretRequest {
            command_id: command_id.to_owned(),
            scope_kind: scope_kind(secret.scope),
            scope_id: secret.scope_id,
            name: secret.name,
            description: secret.description,
            value: secret.value.into_bytes(),
        });
        let response = self.unary(&PUT_SECRET_RPC, &request.0).await?;
        response.secret.map(Secret::from).ok_or(LinkError::Protocol("the host answered a put without the secret"))
    }

    pub async fn delete_secret(&self, command_id: &str, secret_id: &str) -> Result<(), LinkError> {
        let request = secrets_pb::DeleteSecretRequest { command_id: command_id.to_owned(), secret_id: secret_id.to_owned() };
        self.unary(&DELETE_SECRET_RPC, &request).await.map(drop)
    }
}

#[cfg(test)]
#[path = "vault_tests.rs"]
mod tests;
