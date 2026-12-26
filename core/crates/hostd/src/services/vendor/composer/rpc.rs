//! `fugue.vendors.v1.ComposerService`: who may call it and the limits on what a client sends.
//! The callers are those of the vendor service.

use std::sync::Arc;

use fugue_platform::errcode::Code;
use fugue_proto::generated::fugue::vendors::v1 as pb;
use fugue_rpc::{RpcResult, RpcRouter};
use fugue_vendor_contract::composer::{AttachmentCandidate, AttachmentVerdict};
use fugue_vendor_contract::{AttachmentKind, MAX_ATTACHMENTS, MAX_ATTACHMENT_BYTES, MAX_ATTACHMENT_TOTAL_BYTES, MAX_INLINE_TEXT_BYTES};

use super::super::failure::Failed;
use super::super::rpc::{answered, logged, REQUEST_MAX_BYTES};
use super::super::VendorSessions;
use super::vendor_name;
use crate::services::accounts::VendorAccounts;
use crate::services::Core;

const SERVICE: &str = "fugue.vendors.v1.ComposerService";
/// An id, a name or a query a client sends.
const MAX_STRING_BYTES: usize = 256;
/// A file name or a media type.
const MAX_FILE_FIELD_BYTES: usize = 512;
/// The files one prompt carries, and the ones a client probes past that to see the refusal.
const MAX_FILES: usize = 64;

fn within(limit: usize, fields: &[&str]) -> Result<(), Failed> {
    if fields.iter().any(|field| field.len() > limit) {
        return Err(Failed::new(Code::InvalidArgument, "a composer request value is too long"));
    }
    Ok(())
}

fn candidates(files: Vec<pb::AttachmentCandidate>) -> Result<Vec<AttachmentCandidate>, Failed> {
    if files.len() > MAX_FILES {
        return Err(Failed::new(Code::InvalidArgument, "too many files to check at once"));
    }
    let candidate = |file: pb::AttachmentCandidate| {
        if file.name.len().max(file.media_type.len()) > MAX_FILE_FIELD_BYTES {
            return Err(Failed::new(Code::InvalidArgument, "a file name or media type is too long"));
        }
        Ok(AttachmentCandidate { name: file.name, media_type: file.media_type, size: file.size })
    };
    files.into_iter().map(candidate).collect()
}

pub(super) fn attachments(verdicts: Vec<AttachmentVerdict>) -> pb::CheckAttachmentsResponse {
    let kind = |kind| match kind {
        AttachmentKind::Image => pb::AttachmentKind::ATTACHMENT_KIND_IMAGE,
        AttachmentKind::Pdf => pb::AttachmentKind::ATTACHMENT_KIND_PDF,
        AttachmentKind::Text => pb::AttachmentKind::ATTACHMENT_KIND_TEXT,
        _ => pb::AttachmentKind::ATTACHMENT_KIND_UNSUPPORTED,
    };
    let verdict = |verdict: AttachmentVerdict| pb::AttachmentVerdict {
        name: verdict.name,
        media_type: verdict.media_type,
        kind: kind(verdict.kind).into(),
        error: verdict.error,
        ..Default::default()
    };
    let bytes = |limit: usize| i64::try_from(limit).unwrap_or(i64::MAX);
    pb::CheckAttachmentsResponse {
        verdicts: verdicts.into_iter().map(verdict).collect(),
        max_attachments: i32::try_from(MAX_ATTACHMENTS).unwrap_or(i32::MAX),
        max_file_bytes: bytes(MAX_ATTACHMENT_BYTES),
        max_total_bytes: bytes(MAX_ATTACHMENT_TOTAL_BYTES),
        max_inline_text_bytes: bytes(MAX_INLINE_TEXT_BYTES),
        ..Default::default()
    }
}

/// Registers one read: admission, the limit of the whole call, the work and a logged refusal.
macro_rules! read {
    ($core:expr, $host:expr, $router:expr, $method:literal, $request:ty,
     |$service:ident, $accounts:ident, $req:ident| $operation:literal, $ids:expr, $work:expr) => {{
        let (state, shared, checks) = (Arc::clone(&$core.state), Arc::clone($host), Arc::clone(&$core.accounts));
        $router
            .route_unary(SERVICE, $method, move |ctx, $req: $request| {
                let (state, $service, $accounts) = (Arc::clone(&state), Arc::clone(&shared), Arc::clone(&checks));
                async move {
                    let (ids, caller) = ($ids, Arc::clone(&$service));
                    let work = async move { limited($work).await };
                    answered(state, caller, ctx, $operation, ids, work).await
                }
            })
            .with_message_limit(SERVICE, $method, REQUEST_MAX_BYTES)?
    }};
}

async fn limited<T>(work: impl std::future::Future<Output = Result<T, Failed>>) -> Result<T, Failed> {
    let late = |_| Err(Failed::new(Code::DeadlineExceeded, "the vendor session operation failed"));
    tokio::time::timeout(super::UNARY_LIMIT, work).await.unwrap_or_else(late)
}

async fn draft(
    service: Arc<VendorSessions>,
    accounts: Arc<VendorAccounts>,
    request: pb::GetDraftComposerRequest,
) -> Result<pb::GetDraftComposerResponse, Failed> {
    within(MAX_STRING_BYTES, &[&request.workspace_id, &request.query])?;
    if let Some(choice) = request.choice.as_option() {
        let fields = [&choice.model, &choice.effort, &choice.permission_mode, &choice.workspace_id, &choice.root_name];
        within(MAX_STRING_BYTES, &fields.map(String::as_str))?;
    }
    service.draft_composer(accounts.as_ref(), request).await
}

pub(in super::super) fn routes(router: RpcRouter, core: &Arc<Core>, service: &Arc<VendorSessions>) -> RpcResult<RpcRouter> {
    let router = read!(
        core,
        service,
        router,
        "GetDraftComposer",
        pb::GetDraftComposerRequest,
        |s, accounts, req| "draft_composer",
        logged("workspace_id", &req.workspace_id),
        draft(s, accounts, req)
    );
    let router = read!(
        core,
        service,
        router,
        "GetCommandMenu",
        pb::GetCommandMenuRequest,
        |s, _accounts, req| "command_menu",
        logged("session_id", &req.session_id),
        async move {
            within(MAX_STRING_BYTES, &[&req.session_id, &req.workspace_id, &req.root_name, &req.query])?;
            s.command_menu(req).await
        }
    );
    let router = read!(
        core,
        service,
        router,
        "GetComposerState",
        pb::GetComposerStateRequest,
        |s, accounts, req| "composer_state",
        logged("session_id", &req.session_id),
        async move {
            within(MAX_STRING_BYTES, &[&req.session_id])?;
            if req.session_id.is_empty() {
                return Err(Failed::new(Code::InvalidArgument, "the composer state needs a session"));
            }
            s.composer_state(accounts.as_ref(), &req.session_id, req.vendor_exit_code).await
        }
    );
    let router = read!(
        core,
        service,
        router,
        "CheckAttachments",
        pb::CheckAttachmentsRequest,
        |s, accounts, req| "check_attachments",
        String::new(),
        async move {
            let vendor = vendor_name(req.vendor.as_known());
            let files = candidates(req.files)?;
            s.attachments(accounts.as_ref(), vendor, files).await
        }
    );
    Ok(router)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_composer_read_ends_at_the_unary_limit_of_the_go_host() {
        let began = tokio::time::Instant::now();
        let ended = limited(std::future::pending::<Result<(), Failed>>()).await;
        assert_eq!((ended.unwrap_err().code, began.elapsed().as_secs()), (Code::DeadlineExceeded, 5));
    }
}
