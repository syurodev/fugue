//! `fugue.vault.v1.VaultService`: status, setup, unlock by passphrase or recovery key and lock,
//! and the `vault` topic. The port of `internal/app/vault_service.go`.
//!
//! The attempt limit and backoff live in `fugue_vault`, one for both ways of unlocking. A
//! passphrase or recovery key goes into a [`Secret`], which wipes it; the copies the transport
//! made while reading or writing the message are not wiped.

use std::sync::Arc;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_proto::generated::fugue::vault::v1::{
    GetStatusRequest, GetStatusResponse, LockRequest, LockResponse, SetupRequest, SetupResponse, UnlockRequest, UnlockResponse,
    UnlockWithRecoveryRequest, UnlockWithRecoveryResponse, VaultStatus,
};
use fugue_rpc::{CallContext, RpcError, RpcResult, RpcRouter};
use fugue_vault::{retry_after_seconds, Snapshot, State, Vault};

use super::Core;
use crate::errors::{refusal, rpc_error};
use crate::events::{Event, EventHub};
use crate::state::HostState;

const SERVICE: &str = "fugue.vault.v1.VaultService";
const TOPIC: &str = "vault";
const TOPIC_RING: usize = 16;

/// Serves the `vault` topic: its snapshot, and one `vault.changed` for each state change. Called
/// once, at start.
pub(crate) fn register_topic(hub: &Arc<EventHub>, vault: &Vault) -> Result<(), Error> {
    let owned = vault.clone();
    hub.register_ephemeral(TOPIC, TOPIC_RING, move || Ok(payload(&owned.snapshot(), owned.retry_after())))?;
    // The guard holds no `Vault`, and the hub only weakly: the topic already owns the vault.
    let retry_after = vault.retry_after_reader();
    let hub = Arc::downgrade(hub);
    vault.register_lock_guard(move |snapshot| {
        if let Some(hub) = hub.upgrade() {
            // Only fails when the topic was never registered.
            let _unregistered = hub.publish(TOPIC, Event::new("vault.changed", payload(snapshot, retry_after())));
        }
    });
    Ok(())
}

fn payload(snapshot: &Snapshot, retry_after: u64) -> Vec<u8> {
    let mut status = serde_json::json!({
        "state": snapshot.state.as_str(),
        "revision": snapshot.revision,
        "incarnation": snapshot.incarnation,
    });
    if retry_after > 0 {
        status["retry_after_seconds"] = retry_after.into();
    }
    status.to_string().into_bytes()
}

fn status(vault: &Vault) -> VaultStatus {
    let snapshot = vault.snapshot();
    VaultStatus {
        state: snapshot.state.as_str().to_string(),
        revision: snapshot.revision,
        incarnation: snapshot.incarnation,
        retry_after_seconds: seconds(vault.retry_after()),
        ..Default::default()
    }
}

fn seconds(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn require_leased(state: &HostState, ctx: CallContext) -> RpcResult<()> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    state.require_leased(conn_id).map(|_| ())
}

/// The refusal of a failed unlock, worded as the Go host words it.
fn unlock_refusal(vault: &Vault, err: Error) -> RpcError {
    let err = match err.code() {
        // Only a vault with no keyring is "not configured": the app answers it with the setup
        // screen.
        Code::FailedPrecondition if vault.snapshot().state == State::NotConfigured => {
            Error::new(Code::VaultNotConfigured, "the vault is not configured yet")
        }
        Code::PermissionDenied => Error::new(Code::VaultInvalidPassphrase, "the vault passphrase or recovery key is invalid"),
        Code::VaultRateLimited => {
            let retry = retry_after_seconds(&err).map_or(0, seconds);
            return refusal(&err, ErrorDetail { retry_after_seconds: retry, ..Default::default() });
        }
        // Refusals the vault itself words for the client.
        Code::InvalidArgument => err,
        code => Error::wrap(code, "unlock vault", err),
    };
    rpc_error(&err)
}

async fn unlock(vault: &Vault, passphrase: Secret<Vec<u8>>) -> RpcResult<UnlockResponse> {
    vault.unlock(passphrase).await.map_err(|err| unlock_refusal(vault, err))?;
    Ok(UnlockResponse { status: status(vault).into(), ..Default::default() })
}

async fn unlock_with_recovery(vault: &Vault, key: Secret<Vec<u8>>) -> RpcResult<UnlockWithRecoveryResponse> {
    vault.unlock_with_recovery(key).await.map_err(|err| unlock_refusal(vault, err))?;
    Ok(UnlockWithRecoveryResponse { status: status(vault).into(), ..Default::default() })
}

/// The recovery key is in this answer and nowhere else. Awaited in the request's own future and
/// never spawned: a caller that goes away drops it, and nothing is stored (ADR 0007).
async fn setup(vault: &Vault, passphrase: Secret<Vec<u8>>) -> RpcResult<SetupResponse> {
    let recovery = vault.setup(passphrase).await.map_err(|err| {
        rpc_error(&match err.code() {
            Code::AlreadyExists => Error::new(Code::VaultAlreadyConfigured, "the vault is already configured"),
            Code::InvalidArgument => Error::new(Code::InvalidArgument, "passphrase must be at least 8 bytes"),
            code => Error::wrap(code, "setup vault", err),
        })
    })?;
    let recovery_key = recovery.reveal().as_bytes().to_vec();
    Ok(SetupResponse { status: status(vault).into(), recovery_key, ..Default::default() })
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcRouter {
    let (c_status, c_unlock, c_lock) = (Arc::clone(core), Arc::clone(core), Arc::clone(core));
    let (c_setup, c_recover) = (Arc::clone(core), Arc::clone(core));
    router
        .route_unary(SERVICE, "GetStatus", move |ctx, _req: GetStatusRequest| {
            let core = Arc::clone(&c_status);
            async move {
                require_leased(&core.state, ctx)?;
                Ok(GetStatusResponse { status: status(&core.vault).into(), ..Default::default() })
            }
        })
        .route_unary(SERVICE, "Unlock", move |ctx, mut req: UnlockRequest| {
            let core = Arc::clone(&c_unlock);
            // Taken before anything can refuse the call, so that it is always wiped.
            let passphrase = Secret::new(std::mem::take(&mut req.passphrase));
            async move {
                require_leased(&core.state, ctx)?;
                unlock(&core.vault, passphrase).await
            }
        })
        .route_unary(SERVICE, "Setup", move |ctx, mut req: SetupRequest| {
            let core = Arc::clone(&c_setup);
            let passphrase = Secret::new(std::mem::take(&mut req.passphrase));
            async move {
                require_leased(&core.state, ctx)?;
                setup(&core.vault, passphrase).await
            }
        })
        .route_unary(SERVICE, "UnlockWithRecovery", move |ctx, mut req: UnlockWithRecoveryRequest| {
            let core = Arc::clone(&c_recover);
            let key = Secret::new(std::mem::take(&mut req.recovery_key));
            async move {
                require_leased(&core.state, ctx)?;
                unlock_with_recovery(&core.vault, key).await
            }
        })
        .route_unary(SERVICE, "Lock", move |ctx, _req: LockRequest| {
            let core = Arc::clone(&c_lock);
            async move {
                require_leased(&core.state, ctx)?;
                core.vault.lock();
                Ok(LockResponse { status: status(&core.vault).into(), ..Default::default() })
            }
        })
}

#[cfg(test)]
#[path = "../tests/vault.rs"]
mod tests;
