//! `fugue.secrets.v1.SecretService` and the durable `secrets` topic over `fugue-secretstore`,
//! which holds the authorization. There is no call that returns a value. A request is never
//! formatted: `PutSecretRequest.value` has no `debug_redact` in the contract.
//!
//! Every change rebuilds the redactor before it is acknowledged.

mod ui;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::secrets::v1::{
    DeleteSecretRequest, DeleteSecretResponse, ListSecretsRequest, ListSecretsResponse, PutSecretRequest, PutSecretResponse, SecretMeta,
    SecretScopeKind,
};
use fugue_rpc::{CallContext, RpcResult, RpcRouter};
use fugue_secretstore::{event_payload, Caller, ChangesError, Meta, PutSecret, Scope, SecretService, SecretStore};
use fugue_storage::Store;
use fugue_vault::Vault;
use futures::future::BoxFuture;
use futures::FutureExt;

use super::transcript::Masker;
use super::Core;
use crate::config::LogLevel;
use crate::errors::rpc_error;
use crate::events::{DurableTopic, Event, EventHub};
use crate::log::HostLogger;
use crate::state::ClientKind;

const SERVICE: &str = "fugue.secrets.v1.SecretService";
const TOPIC: &str = "secrets";
/// A value of 64 KiB with its name and description, as `secretsRequestMaxBytes`.
const REQUEST_MAX_BYTES: usize = 128 * 1024;

struct Topic(Arc<SecretService>);

impl DurableTopic for Topic {
    fn snapshot(&self) -> BoxFuture<'_, Result<(Vec<u8>, u64), Error>> {
        async move {
            // Every client that can subscribe is one of this machine: the host leases no session.
            let snapshot = self.0.snapshot(Caller::Local).await?;
            Ok((snapshot.payload()?, snapshot.sequence))
        }
        .boxed()
    }

    fn since(&self, seq: u64) -> BoxFuture<'_, Result<Option<Vec<Event>>, Error>> {
        async move {
            let changes = match self.0.changes_since(Caller::Local, seq).await {
                Ok(changes) => changes,
                Err(ChangesError::TooOld) => return Ok(None),
                Err(ChangesError::Failed(error)) => return Err(error),
            };
            // A cursor of 0 passes the journal's check of what it still holds: without its first
            // change the snapshot is sent.
            if seq == 0 && changes.first().is_some_and(|change| change.sequence != 1) {
                return Ok(None);
            }
            let events = changes.into_iter().map(|change| {
                let payload = event_payload(&change.secret_id, &change.scope, &change.name)?;
                Ok(Event::new(kind_of(&change.kind)?, payload).at(change.sequence))
            });
            events.collect::<Result<Vec<_>, Error>>().map(Some)
        }
        .boxed()
    }
}

fn kind_of(stored: &str) -> Result<&'static str, Error> {
    ["secret_put", "secret_deleted"]
        .into_iter()
        .find(|kind| *kind == stored)
        .ok_or_else(|| Error::new(Code::Internal, "unknown secret change kind"))
}

fn caller(core: &Core, ctx: &CallContext) -> RpcResult<Caller> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    Ok(match core.state.require_leased(conn_id)? {
        ClientKind::App => Caller::App,
        ClientKind::Tui | ClientKind::Cli | ClientKind::AppBackground => Caller::Local,
    })
}

/// `None` for unspecified.
fn scope_kind(kind: Option<SecretScopeKind>) -> RpcResult<Option<&'static str>> {
    match kind {
        Some(SecretScopeKind::SECRET_SCOPE_KIND_UNSPECIFIED) => Ok(None),
        Some(SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL) => Ok(Some("global")),
        Some(SecretScopeKind::SECRET_SCOPE_KIND_WORKSPACE) => Ok(Some("workspace")),
        None => Err(rpc_error(&Error::new(Code::InvalidArgument, "unknown secret scope_kind"))),
    }
}

fn wire(meta: Meta) -> SecretMeta {
    let mut out = SecretMeta {
        secret_id: meta.secret_id,
        scope_kind: match meta.scope.kind.as_str() {
            "global" => SecretScopeKind::SECRET_SCOPE_KIND_GLOBAL,
            "workspace" => SecretScopeKind::SECRET_SCOPE_KIND_WORKSPACE,
            _ => SecretScopeKind::SECRET_SCOPE_KIND_UNSPECIFIED,
        }
        .into(),
        scope_id: meta.scope.id,
        name: meta.name,
        description: meta.description,
        ..Default::default()
    };
    let split = |time: SystemTime| {
        let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
        (i64::try_from(since.as_secs()).unwrap_or(i64::MAX), i32::try_from(since.subsec_nanos()).unwrap_or(0))
    };
    for (field, time) in [(&mut out.created_at, meta.created_at), (&mut out.updated_at, meta.updated_at)] {
        let stamp = field.get_or_insert_default();
        (stamp.seconds, stamp.nanos) = split(time);
    }
    out
}

/// The service, with its topic registered. Called once, at start.
pub(crate) fn open(
    store: &Arc<Store>,
    vault: &Vault,
    hub: &Arc<EventHub>,
    logger: &Arc<HostLogger>,
    mask: Arc<dyn Masker>,
) -> Result<Arc<SecretService>, Error> {
    let clock: Arc<dyn Clock> = Arc::new(fugue_platform::clock::SystemClock);
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    let secrets = SecretStore::new(Arc::clone(store), vault.clone(), clock, ids);
    let (published, events, failures) = (Arc::clone(hub), Arc::clone(logger), Arc::clone(logger));
    let publish = move |sequence, kind, payload: Vec<u8>| {
        if let Err(error) = published.publish(TOPIC, Event::new(kind, payload).at(sequence)) {
            events.log(LogLevel::Warn, &format!("publish a secret event: {}", error.code()));
        }
    };
    let mutated = move || {
        let (mask, logger) = (Arc::clone(&mask), Arc::clone(&failures));
        async move {
            // The change is committed, so it is answered; the mask withholds all until it reads.
            if let Err(error) = mask.reread().await {
                logger.log(LogLevel::Warn, &format!("read the protected values: {}", error.code()));
            }
        }
    };
    let service = Arc::new(SecretService::new(secrets, publish, mutated));
    hub.register_durable(TOPIC, Arc::new(Topic(Arc::clone(&service))))?;
    Ok(service)
}

pub(crate) use ui::ui_module;

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcResult<RpcRouter> {
    let (list_core, list) = (Arc::clone(core), Arc::clone(&core.secrets));
    let (put_core, put) = (Arc::clone(core), Arc::clone(&core.secrets));
    let (delete_core, delete) = (Arc::clone(core), Arc::clone(&core.secrets));
    router
        .route_unary(SERVICE, "ListSecrets", move |ctx, req: ListSecretsRequest| {
            let (core, service) = (Arc::clone(&list_core), Arc::clone(&list));
            async move {
                let caller = caller(&core, &ctx)?;
                let kind = scope_kind(req.scope_kind.as_known())?.unwrap_or_default();
                let scope = Scope { kind: kind.to_owned(), id: req.scope_id };
                let metas = service.list(caller, Some(scope)).await.map_err(|e| rpc_error(&e))?;
                Ok(ListSecretsResponse { secrets: metas.into_iter().map(wire).collect(), ..Default::default() })
            }
        })
        .route_unary(SERVICE, "PutSecret", move |ctx, req: PutSecretRequest| {
            let (core, service) = (Arc::clone(&put_core), Arc::clone(&put));
            async move {
                // Wrapped first, so that it is wiped whatever refuses the call. The request is
                // never formatted: `value` has no `debug_redact` in the contract.
                let value = Secret::new(req.value);
                let caller = caller(&core, &ctx)?;
                let kind = scope_kind(req.scope_kind.as_known())?;
                let kind = kind.ok_or_else(|| rpc_error(&Error::new(Code::InvalidArgument, "scope_kind is required")))?;
                let command = PutSecret {
                    command_id: req.command_id,
                    scope: Scope { kind: kind.to_owned(), id: req.scope_id },
                    name: req.name,
                    description: req.description,
                    value,
                };
                let meta = service.put(caller, command).await.map_err(|e| rpc_error(&e))?;
                let mut response = PutSecretResponse::default();
                *response.secret.get_or_insert_default() = wire(meta);
                Ok(response)
            }
        })
        .route_unary(SERVICE, "DeleteSecret", move |ctx, req: DeleteSecretRequest| {
            let (core, service) = (Arc::clone(&delete_core), Arc::clone(&delete));
            async move {
                let caller = caller(&core, &ctx)?;
                let deleted = service.delete(caller, req.command_id, req.secret_id).await.map_err(|e| rpc_error(&e))?;
                Ok(DeleteSecretResponse { deleted, ..Default::default() })
            }
        })
        .with_message_limit(SERVICE, "PutSecret", REQUEST_MAX_BYTES)
}
