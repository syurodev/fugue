//! The wire of `fugue.ssh.v1.SshConfigService` (`ssh_handler.go`). Only the app client may call
//! it (ssh.mdx §8). A request with a secret is never formatted, and its secret is wiped whatever
//! refuses the call.

use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::ssh::v1 as pb;
use fugue_rpc::{BoxEventStream, CallContext, RpcError, RpcResult, RpcRouter};
use futures::stream;

use super::check::{Progress, Tested};
use super::client::{Hop, Status, Step, StepEvent};
use super::import::Imported;
use super::model::{Auth, Config, Draft, SaveMode, Scope, ScopeKind};
use super::remove::{Deleted, User};
use super::save::Saved;
use super::{Listing, SshConfigs};
use crate::errors::rpc_error;
use crate::services::Core;
use crate::state::ClientKind;

const SERVICE: &str = "fugue.ssh.v1.SshConfigService";
/// Room for a step with every fingerprint of a large `known_hosts`.
const TEST_SEND_MAX_BYTES: usize = 8 << 20;

/// An error of the service under the name of the operation: the Go host sends that name and keeps
/// the cause to itself (`sshErr`).
fn refused(operation: &'static str) -> impl FnOnce(Error) -> RpcError {
    move |error| rpc_error(&Error::wrap(error.code(), operation, error))
}

fn caller(core: &Core, ctx: &CallContext) -> RpcResult<()> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    if core.state.require_leased(conn_id)? != ClientKind::App {
        return Err(rpc_error(&Error::new(Code::PermissionDenied, "only the app client may manage SSH configurations")));
    }
    Ok(())
}

/// Routes one method: the caller is checked before `$body` runs.
macro_rules! method {
    ($router:ident, $core:expr, $ssh:expr, $name:literal, |$service:ident, $req:ident: $request:ty| $body:expr) => {
        let (core, service) = (Arc::clone($core), Arc::clone($ssh));
        let $router = $router.route_unary(SERVICE, $name, move |ctx, $req: $request| {
            let (core, $service) = (Arc::clone(&core), Arc::clone(&service));
            async move {
                caller(&core, &ctx)?;
                $body
            }
        });
    };
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>, ssh: &Arc<SshConfigs>) -> RpcRouter {
    method!(router, core, ssh, "List", |ssh, req: pb::ListRequest| {
        let listing = ssh.list(req.workspace_id).await.map_err(refused("list ssh configurations"))?;
        let mut response = pb::ListResponse::default();
        match listing {
            Listing::Full(configs) => response.configs = configs.into_iter().map(wire).collect(),
            Listing::Withheld(summaries) => {
                response.details_withheld = true;
                response.configs = summaries.into_iter().map(|(id, name, scope)| summary(id, name, scope)).collect();
            }
        }
        Ok(response)
    });
    method!(router, core, ssh, "Get", |ssh, req: pb::GetRequest| {
        let config = ssh.get(req.id, req.workspace_id).await.map_err(refused("get ssh configuration"))?;
        let mut response = pb::GetResponse::default();
        *response.config.get_or_insert_default() = wire(config);
        Ok(response)
    });
    method!(router, core, ssh, "Save", |ssh, req: pb::SaveRequest| {
        // Wrapped first, so that it is wiped whatever refuses the call.
        let secret = Secret::new(req.secret);
        let config = req.config.into_option().ok_or_else(|| rpc_error(&Error::new(Code::InvalidArgument, "config is required")))?;
        let draft = draft(config).map_err(|e| rpc_error(&e))?;
        let out =
            ssh.save(draft, secret, req.clear_secret, req.confirm, req.workspace_id).await.map_err(refused("save ssh configuration"))?;
        let mut response = pb::SaveResponse::default();
        match out {
            Saved::Done(saved) => *response.config.get_or_insert_default() = wire(*saved),
            Saved::Confirm { users, hidden } => {
                response.confirmation_required = true;
                response.users = wire_users(users);
                response.hidden_users = hidden;
            }
        }
        Ok(response)
    });
    method!(router, core, ssh, "Delete", |ssh, req: pb::DeleteRequest| {
        let out = ssh.delete(req.id, req.workspace_id, req.confirm).await;
        out.map(deleted).map_err(refused("delete ssh configuration"))
    });
    method!(router, core, ssh, "Duplicate", |ssh, req: pb::DuplicateRequest| {
        let copy = ssh.duplicate(req.id, req.workspace_id, req.name).await.map_err(refused("duplicate ssh configuration"))?;
        let mut response = pb::DuplicateResponse::default();
        *response.config.get_or_insert_default() = wire(copy);
        Ok(response)
    });
    method!(router, core, ssh, "ImportCandidates", |ssh, _req: pb::ImportCandidatesRequest| {
        ssh.import_candidates().await.map(imported).map_err(refused("import ssh candidates"))
    });
    method!(router, core, ssh, "ProvideSecret", |ssh, req: pb::ProvideSecretRequest| {
        let secret = Secret::new(req.secret);
        ssh.provide_secret(req.id, req.workspace_id, secret).await.map_err(refused("provide ssh secret"))?;
        Ok(pb::ProvideSecretResponse::default())
    });
    method!(router, core, ssh, "TrustHostKey", |ssh, req: pb::TrustHostKeyRequest| {
        let trusted = ssh.trust_host_key(req.id, req.workspace_id, req.fingerprint).await;
        let config = trusted.map_err(refused("trust ssh host key"))?;
        let mut response = pb::TrustHostKeyResponse::default();
        *response.config.get_or_insert_default() = wire(config);
        Ok(response)
    });
    test_route(router, core, ssh)
}

fn test_route(router: RpcRouter, core: &Arc<Core>, ssh: &Arc<SshConfigs>) -> RpcRouter {
    let (core, ssh) = (Arc::clone(core), Arc::clone(ssh));
    router.route_server_stream(SERVICE, "Test", TEST_SEND_MAX_BYTES, move |ctx, req: pb::TestRequest| {
        let (core, ssh) = (Arc::clone(&core), Arc::clone(&ssh));
        async move {
            caller(&core, &ctx)?;
            let tested = ssh.test(req.id, req.workspace_id).await.map_err(refused("test ssh configuration"))?;
            Ok(progress(tested))
        }
    })
}

/// The stream of a test ends with its result.
fn progress(tested: Tested) -> BoxEventStream<pb::TestResponse> {
    Box::pin(stream::unfold(Some(tested), |tested| async move {
        let mut tested = tested?;
        let message = tested.recv().await?;
        let (event, rest) = match message {
            Ok(Progress::Step(step)) => (pb::test_response::Event::Step(Box::new(wire_step(step))), Some(tested)),
            Ok(Progress::Done { ok, failed, warnings }) => {
                let warnings = warnings.into_iter().map(str::to_owned).collect();
                let mut result = pb::SshTestResult { ok, warnings, ..Default::default() };
                if let Some(failed) = failed {
                    *result.failed.get_or_insert_default() = wire_step(failed);
                }
                (pb::test_response::Event::Result(Box::new(result)), None)
            }
            Err(error) => return Some((Err(refused("test ssh configuration")(error)), None)),
        };
        Some((Ok(pb::TestResponse { event: Some(event), ..Default::default() }), rest))
    }))
}

fn wire_step(event: StepEvent) -> pb::SshTestStep {
    let step = match event.step {
        Step::Dns => pb::SshStep::SSH_STEP_DNS,
        Step::Tcp => pb::SshStep::SSH_STEP_TCP,
        Step::Handshake => pb::SshStep::SSH_STEP_HANDSHAKE,
        Step::HostKey => pb::SshStep::SSH_STEP_HOST_KEY,
        Step::Auth => pb::SshStep::SSH_STEP_AUTH,
        Step::Jump => pb::SshStep::SSH_STEP_JUMP,
        Step::Channel => pb::SshStep::SSH_STEP_CHANNEL,
    };
    let hop = match event.hop {
        Hop::Target => pb::SshHop::SSH_HOP_TARGET,
        Hop::Jump => pb::SshHop::SSH_HOP_JUMP,
    };
    let status = match event.status {
        Status::Running => pb::SshStepStatus::SSH_STEP_STATUS_RUNNING,
        Status::Ok => pb::SshStepStatus::SSH_STEP_STATUS_OK,
        Status::Failed => pb::SshStepStatus::SSH_STEP_STATUS_FAILED,
    };
    pb::SshTestStep {
        step: step.into(),
        hop: hop.into(),
        status: status.into(),
        error_code: event.code.map(|code| code.to_string()).unwrap_or_default(),
        fingerprint: event.fingerprint,
        known_fingerprints: event.known,
        ..Default::default()
    }
}

fn draft(config: pb::SshConfig) -> Result<Draft, Error> {
    if config.port > 65535 {
        return Err(Error::new(Code::SSHInvalidConfig, "port must be between 1 and 65535"));
    }
    Ok(Draft {
        auth: match config.auth.as_known() {
            Some(pb::SshAuth::SSH_AUTH_KEY_FILE) => Some(Auth::KeyFile),
            Some(pb::SshAuth::SSH_AUTH_AGENT) => Some(Auth::Agent),
            Some(pb::SshAuth::SSH_AUTH_PASSWORD) => Some(Auth::Password),
            Some(pb::SshAuth::SSH_AUTH_UNSPECIFIED) | None => None,
        },
        save_mode: match config.save_mode.as_known() {
            Some(pb::SshSaveMode::SSH_SAVE_MODE_FOREVER) => Some(SaveMode::Forever),
            Some(pb::SshSaveMode::SSH_SAVE_MODE_UNTIL_RESTART) => Some(SaveMode::UntilRestart),
            Some(pb::SshSaveMode::SSH_SAVE_MODE_NEVER) => Some(SaveMode::Never),
            Some(pb::SshSaveMode::SSH_SAVE_MODE_UNSPECIFIED) | None => None,
        },
        scope_kind: match config.scope_kind.as_known() {
            Some(pb::SshScopeKind::SSH_SCOPE_KIND_GLOBAL) => Some(ScopeKind::Global),
            Some(pb::SshScopeKind::SSH_SCOPE_KIND_WORKSPACE) => Some(ScopeKind::Workspace),
            Some(pb::SshScopeKind::SSH_SCOPE_KIND_UNSPECIFIED) | None => None,
        },
        id: config.id,
        name: config.name,
        host: config.host,
        port: config.port,
        user: config.user,
        key_path: config.key_path,
        proxy_jump_id: config.proxy_jump_id,
        workspace_id: config.workspace_id,
    })
}

fn scope_kind(kind: ScopeKind) -> pb::SshScopeKind {
    match kind {
        ScopeKind::Global => pb::SshScopeKind::SSH_SCOPE_KIND_GLOBAL,
        ScopeKind::Workspace => pb::SshScopeKind::SSH_SCOPE_KIND_WORKSPACE,
    }
}

/// What a locked vault leaves of a configuration.
fn summary(id: String, name: String, scope: Scope) -> pb::SshConfig {
    pb::SshConfig { id, name, scope_kind: scope_kind(scope.kind).into(), workspace_id: scope.workspace_id, ..Default::default() }
}

pub(super) fn wire(config: Config) -> pb::SshConfig {
    let mut out = pb::SshConfig {
        host: config.host,
        port: config.port,
        user: config.user,
        auth: match config.auth {
            Auth::KeyFile => pb::SshAuth::SSH_AUTH_KEY_FILE,
            Auth::Agent => pb::SshAuth::SSH_AUTH_AGENT,
            Auth::Password => pb::SshAuth::SSH_AUTH_PASSWORD,
        }
        .into(),
        key_path: config.key_path,
        save_mode: match config.save_mode {
            SaveMode::Forever => pb::SshSaveMode::SSH_SAVE_MODE_FOREVER,
            SaveMode::UntilRestart => pb::SshSaveMode::SSH_SAVE_MODE_UNTIL_RESTART,
            SaveMode::Never => pb::SshSaveMode::SSH_SAVE_MODE_NEVER,
        }
        .into(),
        proxy_jump_id: config.proxy_jump_id,
        trusted_host_keys: config.trusted_host_keys,
        has_secret: config.has_secret,
        ..summary(config.id, config.name, config.scope)
    };
    let split = |at: Duration| (i64::try_from(at.as_secs()).unwrap_or(i64::MAX), i32::try_from(at.subsec_nanos()).unwrap_or(0));
    for (field, at) in [(&mut out.created_at, config.created_at), (&mut out.updated_at, config.updated_at)] {
        let stamp = field.get_or_insert_default();
        (stamp.seconds, stamp.nanos) = split(at);
    }
    out
}

fn wire_users(users: Vec<User>) -> Vec<pb::SshConfigUser> {
    users
        .into_iter()
        .map(|user| pb::SshConfigUser { kind: user.kind.to_owned(), id: user.id, name: user.name, ..Default::default() })
        .collect()
}

fn deleted(out: Deleted) -> pb::DeleteResponse {
    pb::DeleteResponse { deleted: out.deleted, users: wire_users(out.users), hidden_users: out.hidden, ..Default::default() }
}

fn imported(found: Imported) -> pb::ImportCandidatesResponse {
    let candidates = found.candidates.into_iter().map(|c| pb::SshImportCandidate {
        alias: c.alias,
        host: c.host,
        port: c.port,
        user: c.user,
        key_path: c.key_path,
        proxy_jump: c.proxy_jump,
        ..Default::default()
    });
    let issues = found.issues.into_iter().map(|i| pb::SshImportIssue {
        file: i.file,
        line: i.line,
        reason: i.reason.to_owned(),
        ..Default::default()
    });
    pb::ImportCandidatesResponse { candidates: candidates.collect(), issues: issues.collect(), ..Default::default() }
}
