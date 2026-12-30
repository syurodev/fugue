//! The routes of the probe, the steer, the queue and the live controls.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_platform::redact::Secret;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_rpc::{RpcResult, RpcRouter};
use fugue_vendor_contract::{Attachment, Capability, CheckOutcome, EffortSwitch, FileReference, ModeSwitch};

use super::controls::Action;
use super::failure::Failed;
use super::ops::Message;
use super::rpc::{answered, logged, unary, INPUT_MAX_BYTES, REQUEST_MAX_BYTES, SERVICE};
use super::start::CLAUDE;
use super::VendorSessions;
use crate::services::accounts::Checked;
use crate::services::Core;

/// A request names each vendor once; more are cut.
const PROBES_MAX: usize = 8;
/// The calls bounded by [`REQUEST_MAX_BYTES`].
const SMALL: [&str; 15] = [
    "ProbeVendors",
    "SetSessionMode",
    "SetSessionModel",
    "SetSessionEffort",
    "GetContextUsage",
    "GetSessionMcpStatus",
    "ReconnectSessionMcp",
    "ToggleSessionMcp",
    "AuthenticateSessionMcp",
    "SubmitSessionMcpOAuthCallback",
    "StopSessionTask",
    "BackgroundSessionTask",
    "CancelSessionQueued",
    "CancelQueuedPrompts",
    "SendWaitingNow",
];

pub(super) fn message(session_id: String, text: String, attachments: Vec<pb::Attachment>, files: Vec<pb::FileReference>) -> Message {
    let files = files
        .into_iter()
        .map(|f| {
            let folder = f.kind == pb::FileReferenceKind::FILE_REFERENCE_KIND_FOLDER;
            FileReference { name: f.name, path: f.path, folder, size: f.size }
        })
        .collect();
    let attachments = attachments
        .into_iter()
        .map(|a| Attachment { name: a.name, media_type: a.media_type, data: a.data.into(), ..Attachment::default() })
        .collect();
    Message { session_id, text, attachments, files }
}

fn capability(caps: &Capability) -> pb::Capability {
    let mode_switch = match caps.mode.switch {
        Some(ModeSwitch::Immediate) => pb::PermissionModeSwitch::PERMISSION_MODE_SWITCH_IMMEDIATE,
        Some(ModeSwitch::NextTurn) => pb::PermissionModeSwitch::PERMISSION_MODE_SWITCH_NEXT_TURN,
        None => pb::PermissionModeSwitch::PERMISSION_MODE_SWITCH_UNSPECIFIED,
    };
    let effort_switch = match caps.effort_switch {
        Some(EffortSwitch::Immediate) => pb::EffortSwitch::EFFORT_SWITCH_IMMEDIATE,
        Some(EffortSwitch::NextTurn) => pb::EffortSwitch::EFFORT_SWITCH_NEXT_TURN,
        None => pb::EffortSwitch::EFFORT_SWITCH_UNSPECIFIED,
    };
    let options = caps.mode.info.iter().map(|mode| pb::PermissionModeOption {
        id: mode.id.clone(),
        label: mode.label.clone(),
        auto_approves: mode.auto_approves,
        ..Default::default()
    });
    pb::Capability {
        per_request_approval: caps.per_request_approval,
        block_all_tool_calls: caps.block_all_tool_calls,
        interrupt: caps.interrupt,
        steer: caps.steer,
        resume: caps.resume,
        partial_deltas: caps.partial_deltas,
        vendor_slash_commands: caps.vendor_slash_commands,
        direct_quota: caps.direct_quota,
        model_list: caps.model_list,
        effort: caps.effort,
        image_input: caps.image_input,
        file_input: caps.file_input,
        permission_modes: caps.mode.modes.clone(),
        permission_mode_switch: mode_switch.into(),
        permission_mode_options: options.collect(),
        live_model_switch: caps.live_model_switch,
        context_usage: caps.context_usage,
        live_mcp_control: caps.live_mcp_control,
        background_task_control: caps.background_task_control,
        effort_switch: effort_switch.into(),
        ..Default::default()
    }
}

/// Only a successful check says anything more than its outcome.
fn probed(checked: &Checked) -> pb::VendorProbe {
    let probe = checked.probe.as_ref().filter(|_| checked.outcome == CheckOutcome::Ok);
    pb::VendorProbe {
        vendor: pb::Vendor::VENDOR_CLAUDE.into(),
        version: probe.map(|probe| probe.version.clone()).unwrap_or_default(),
        login: probe.map(|probe| probe.login.as_str().to_owned()).unwrap_or_default(),
        capability: capability(&probe.map(|probe| probe.capability.clone()).unwrap_or_default()).into(),
        outcome: checked.outcome.as_str().to_owned(),
        ..Default::default()
    }
}

/// How many vendors a request names; an empty list means Claude, the only one served.
fn asked(vendors: impl Iterator<Item = Option<pb::Vendor>>) -> Result<usize, Failed> {
    let mut count = 0;
    for vendor in vendors {
        if vendor != Some(pb::Vendor::VENDOR_CLAUDE) {
            return Err(Failed::new(Code::VendorUnsupported, "the vendor is not supported yet"));
        }
        count += 1;
    }
    Ok(count.clamp(1, PROBES_MAX))
}

fn probe_route(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcRouter {
    let (core, shared) = (Arc::clone(core), Arc::clone(service));
    router.route_unary(SERVICE, "ProbeVendors", move |ctx, req: pb::ProbeVendorsRequest| {
        let (core, service) = (Arc::clone(&core), Arc::clone(&shared));
        async move {
            let state = Arc::clone(&core.state);
            answered(state, service, ctx, "probe", String::new(), async move {
                let count = asked(req.vendors.iter().map(|vendor| vendor.as_known()))?;
                let checked = core.accounts.probe(CLAUDE, req.refresh).await;
                let probes = std::iter::repeat_with(|| probed(&checked)).take(count).collect();
                Ok(pb::ProbeVendorsResponse { probes, ..Default::default() })
            })
            .await
        }
    })
}

pub(super) fn routes(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcResult<RpcRouter> {
    let router = probe_route(router, core, service);
    let router = unary!(core, service, router, "Steer", pb::SteerRequest, |s, req| "steer", logged("session_id", &req.session_id), {
        s.steer_command(&req.command_id, message(req.session_id, req.text, req.attachments, req.files)).await?;
        Ok(pb::SteerResponse::default())
    });
    let router =
        unary!(core, service, router, "QueuePrompt", pb::QueuePromptRequest, |s, req| "queue", logged("session_id", &req.session_id), {
            s.queue_command(message(req.session_id, req.text, req.attachments, req.files)).await?;
            Ok(pb::QueuePromptResponse::default())
        });
    let router = unary!(
        core,
        service,
        router,
        "CancelQueuedPrompts",
        pb::CancelQueuedPromptsRequest,
        |s, req| "cancel_queued_prompts",
        logged("session_id", &req.session_id),
        {
            let (cancelled, message) = s.cancel_queued_prompts(&req.command_id, &req.session_id, &req.prompt_id).await?;
            Ok(pb::CancelQueuedPromptsResponse { cancelled, message: message.to_owned(), ..Default::default() })
        }
    );
    let router = switches(router, core, service);
    let mut router = tasks(mcp(router, core, service), core, service);
    for method in SMALL {
        router = router.with_message_limit(SERVICE, method, REQUEST_MAX_BYTES)?;
    }
    router = router.with_message_limit(SERVICE, "Steer", INPUT_MAX_BYTES)?;
    router.with_message_limit(SERVICE, "QueuePrompt", INPUT_MAX_BYTES)
}

fn switches(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcRouter {
    let router = unary!(
        core,
        service,
        router,
        "SetSessionMode",
        pb::SetSessionModeRequest,
        |s, req| "set_mode",
        logged("session_id", &req.session_id),
        {
            let view = s.set_mode_command(&req.command_id, &req.session_id, &req.mode).await?;
            Ok(pb::SetSessionModeResponse { session: view.proto().into(), ..Default::default() })
        }
    );
    let router = unary!(
        core,
        service,
        router,
        "SetSessionModel",
        pb::SetSessionModelRequest,
        |s, req| "set_model",
        logged("session_id", &req.session_id),
        {
            let view = s.set_model_command(&req.command_id, &req.session_id, &req.model).await?;
            Ok(pb::SetSessionModelResponse { session: view.proto().into(), ..Default::default() })
        }
    );
    let router = unary!(
        core,
        service,
        router,
        "SetSessionEffort",
        pb::SetSessionEffortRequest,
        |s, req| "set_effort",
        logged("session_id", &req.session_id),
        {
            let view = s.set_effort_command(&req.command_id, &req.session_id, &req.effort).await?;
            Ok(pb::SetSessionEffortResponse { session: view.proto().into(), ..Default::default() })
        }
    );
    unary!(
        core,
        service,
        router,
        "GetContextUsage",
        pb::GetContextUsageRequest,
        |s, req| "context_usage",
        logged("session_id", &req.session_id),
        {
            let usage = s.context_usage(&req.session_id).await?;
            let categories = usage.categories.into_iter().map(|row| pb::ContextUsageCategory {
                name: row.name,
                tokens: row.tokens,
                deferred: row.deferred,
                ..Default::default()
            });
            Ok(pb::GetContextUsageResponse {
                model: usage.model,
                used_tokens: usage.used_tokens,
                window_tokens: usage.window_tokens,
                percentage: usage.percentage,
                categories: categories.collect(),
                auto_compact_enabled: usage.auto_compact_enabled,
                auto_compact_at: usage.auto_compact_at,
                ..Default::default()
            })
        }
    )
}

fn mcp(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcRouter {
    let router = unary!(
        core,
        service,
        router,
        "GetSessionMcpStatus",
        pb::GetSessionMcpStatusRequest,
        |s, req| "mcp_status",
        logged("session_id", &req.session_id),
        {
            let servers = s.mcp_status(&req.session_id).await?.into_iter();
            let servers = servers.map(|server| pb::McpServerStatus { name: server.name, status: server.status, ..Default::default() });
            Ok(pb::GetSessionMcpStatusResponse { servers: servers.collect(), ..Default::default() })
        }
    );
    let router = unary!(
        core,
        service,
        router,
        "ReconnectSessionMcp",
        pb::ReconnectSessionMcpRequest,
        |s, req| "mcp_reconnect",
        logged("session_id", &req.session_id),
        {
            s.action_command(&req.command_id, &req.session_id, Action::McpReconnect(req.name)).await?;
            Ok(pb::ReconnectSessionMcpResponse::default())
        }
    );
    let router = unary!(
        core,
        service,
        router,
        "ToggleSessionMcp",
        pb::ToggleSessionMcpRequest,
        |s, req| "mcp_toggle",
        logged("session_id", &req.session_id),
        {
            s.action_command(&req.command_id, &req.session_id, Action::McpToggle(req.name, req.enabled)).await?;
            Ok(pb::ToggleSessionMcpResponse::default())
        }
    );
    let router = unary!(
        core,
        service,
        router,
        "AuthenticateSessionMcp",
        pb::AuthenticateSessionMcpRequest,
        |s, req| "mcp_authenticate",
        logged("session_id", &req.session_id),
        {
            let auth = s.authenticate_command(&req.command_id, &req.session_id, req.name).await?;
            // The one place the URL is shown: the answer to the client that asked.
            let auth_url = auth.auth_url.reveal().clone();
            Ok(pb::AuthenticateSessionMcpResponse { auth_url, callback_expected: auth.callback_expected, ..Default::default() })
        }
    );
    let (state, shared) = (Arc::clone(&core.state), Arc::clone(service));
    router.route_unary(SERVICE, "SubmitSessionMcpOAuthCallback", move |ctx, mut req: pb::SubmitSessionMcpOAuthCallbackRequest| {
        let (state, service) = (Arc::clone(&state), Arc::clone(&shared));
        // Wrapped first, so that it is wiped whatever refuses the call.
        let url = Secret::new(std::mem::take(&mut req.callback_url));
        async move {
            let (ids, caller) = (logged("session_id", &req.session_id), Arc::clone(&service));
            answered(state, caller, ctx, "mcp_oauth_callback", ids, async move {
                service.action_command(&req.command_id, &req.session_id, Action::McpCallback(req.name, url)).await?;
                Ok(pb::SubmitSessionMcpOAuthCallbackResponse::default())
            })
            .await
        }
    })
}

fn tasks(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcRouter {
    let router = unary!(
        core,
        service,
        router,
        "StopSessionTask",
        pb::StopSessionTaskRequest,
        |s, req| "stop_task",
        logged("session_id", &req.session_id),
        {
            s.action_command(&req.command_id, &req.session_id, Action::StopTask(req.task_id)).await?;
            Ok(pb::StopSessionTaskResponse::default())
        }
    );
    let router = unary!(
        core,
        service,
        router,
        "BackgroundSessionTask",
        pb::BackgroundSessionTaskRequest,
        |s, req| "background_task",
        logged("session_id", &req.session_id),
        {
            let background = s.background_command(&req.command_id, &req.session_id, req.tool_use_id).await?;
            Ok(pb::BackgroundSessionTaskResponse { background, ..Default::default() })
        }
    );
    let router = super::send_now::route(router, core, service);
    unary!(
        core,
        service,
        router,
        "CancelSessionQueued",
        pb::CancelSessionQueuedRequest,
        |s, req| "cancel_queued",
        logged("session_id", &req.session_id),
        {
            let receipt = s.cancel_queued_command(&req.command_id, &req.session_id).await?;
            let response =
                pb::CancelSessionQueuedResponse { cancelled: receipt.cancelled, still_queued: receipt.still_queued, ..Default::default() };
            Ok(response)
        }
    )
}
