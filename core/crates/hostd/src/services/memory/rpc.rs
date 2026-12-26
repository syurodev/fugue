//! The ten calls of `fugue.memory.v1.MemoryService`: the port of `memory_handler.go` and of the
//! service of `internal/app`.
//!
//! Who may call: every call needs the lease of a client of this machine, read before the request
//! is looked at. A vendor's processes get none (`Hello` refuses them), and the host leases no
//! session, so an agent cannot reach these calls. Verify and restore are a person's writes and so
//! are every write here. An import, preview and apply, is the desktop app's alone.

use std::future::Future;
use std::sync::Arc;

use fugue_memory::{
    AddInput, AnchorInput, ApplyInput, Author, Failure, InvalidateInput, ListFilter, Provenance, RestoreInput, SearchInput, Time,
    UpdateInput, Validity, VerifyInput, EXPORT_MAX_BYTES,
};
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_proto::generated::fugue::memory::v1 as pb;
use fugue_rpc::{CallContext, RpcError, RpcMessage, RpcResult, RpcRouter};

use super::wire::{self, invalid};
use super::MemoryHost;
use crate::errors::{refusal, rpc_error};
use crate::services::Core;
use crate::state::ClientKind;

const SERVICE: &str = "fugue.memory.v1.MemoryService";
/// `MemoryRequestMaxBytes`.
const REQUEST_MAX_BYTES: usize = 256 * 1024;
/// A file of the largest size in its envelope.
const IMPORT_MAX_BYTES: usize = EXPORT_MAX_BYTES + 64 * 1024;
const PREVIEW: &str = "PreviewImport";

/// The word of the caller's kind, as provenance records it.
fn word(kind: ClientKind) -> &'static str {
    match kind {
        ClientKind::Tui => "tui",
        ClientKind::Cli => "cli",
        ClientKind::App => "app",
        ClientKind::AppBackground => "app_background",
    }
}

fn caller(core: &Core, ctx: &CallContext) -> RpcResult<ClientKind> {
    let conn_id = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    core.state.require_leased(conn_id)
}

/// The words are the Go host's, which asks its check of the app state.
fn app_only(caller: ClientKind) -> RpcResult<()> {
    match caller {
        ClientKind::App => Ok(()),
        _ => Err(rpc_error(&Error::new(Code::PermissionDenied, "only the app client may use the app state"))),
    }
}

fn refused(failure: Failure) -> RpcError {
    let detail = ErrorDetail { current_revision: failure.current_revision.unwrap_or_default(), ..Default::default() };
    refusal(&failure.error, detail)
}

fn unary<Req, Res, F, Fut>(router: RpcRouter, core: &Arc<Core>, method: &str, handler: F) -> RpcRouter
where
    Req: RpcMessage,
    Res: RpcMessage,
    F: Fn(Arc<MemoryHost>, ClientKind, Req) -> Fut + Copy + Send + Sync + 'static,
    Fut: Future<Output = RpcResult<Res>> + Send + 'static,
{
    let core = Arc::clone(core);
    router.route_unary(SERVICE, method, move |ctx, req: Req| {
        let core = Arc::clone(&core);
        async move {
            let caller = caller(&core, &ctx)?;
            handler(Arc::clone(&core.memory), caller, req).await
        }
    })
}

async fn list(host: Arc<MemoryHost>, _: ClientKind, req: pb::ListEntriesRequest) -> RpcResult<pb::ListEntriesResponse> {
    let filter = ListFilter {
        kind: wire::kind(req.kind.as_known())?,
        author: wire::author(req.author.as_known())?,
        validity: wire::validity(req.validity.as_known())?,
        verified: req.verified,
        workspace_id: req.workspace_id,
    };
    let entries = host.memory.list(filter).await.map_err(refused)?;
    Ok(pb::ListEntriesResponse { entries: entries.into_iter().map(wire::entry).collect(), ..Default::default() })
}

async fn search(host: Arc<MemoryHost>, _: ClientKind, req: pb::SearchEntriesRequest) -> RpcResult<pb::SearchEntriesResponse> {
    let validity = wire::validity(req.validity.as_known())?;
    let input = SearchInput {
        kind: wire::kind(req.kind.as_known())?,
        author: wire::author(req.author.as_known())?,
        validity,
        include_invalid: req.include_invalid || matches!(validity, Some(Validity::Invalid | Validity::Superseded)),
        limit: usize::try_from(req.limit).unwrap_or_default(),
        verified: req.verified,
        workspace_id: req.workspace_id,
        query: req.query,
    };
    let found = host.memory.search(input).await.map_err(refused)?;
    let results = found.results.into_iter().map(wire::found).collect();
    Ok(pb::SearchEntriesResponse { results, approximate: found.approximate, ..Default::default() })
}

async fn get(host: Arc<MemoryHost>, _: ClientKind, req: pb::GetEntryRequest) -> RpcResult<pb::GetEntryResponse> {
    let entry = if !req.id.trim().is_empty() {
        host.memory.get(&req.workspace_id, &req.id).await
    } else if !req.label.trim().is_empty() {
        host.memory.get_by_label(&req.workspace_id, &req.label).await
    } else {
        return Err(invalid("either id or label is required"));
    };
    let mut response = pb::GetEntryResponse::default();
    *response.entry.get_or_insert_default() = wire::entry(entry.map_err(refused)?);
    Ok(response)
}

async fn history(host: Arc<MemoryHost>, _: ClientKind, req: pb::GetEntryHistoryRequest) -> RpcResult<pb::GetEntryHistoryResponse> {
    let revisions = host.memory.history(&req.workspace_id, &req.entry_id).await.map_err(refused)?;
    Ok(pb::GetEntryHistoryResponse { history: revisions.into_iter().map(wire::history).collect(), ..Default::default() })
}

async fn write(host: Arc<MemoryHost>, caller: ClientKind, req: pb::WriteEntryRequest) -> RpcResult<pb::WriteEntryResponse> {
    use pb::WriteEntryOp as Op;
    let op = match req.op.as_known() {
        Some(op @ (Op::WRITE_ENTRY_OP_ADD | Op::WRITE_ENTRY_OP_UPDATE | Op::WRITE_ENTRY_OP_INVALIDATE)) => op,
        _ => return Err(invalid("op is required")),
    };
    let kind = wire::kind(req.kind.as_known())?;
    if kind.is_none() && op != Op::WRITE_ENTRY_OP_INVALIDATE {
        return Err(invalid("kind is required"));
    }
    let provenance = Provenance { principal: word(caller).to_owned(), ..Provenance::default() };
    let written = if op == Op::WRITE_ENTRY_OP_INVALIDATE {
        let input = InvalidateInput {
            workspace_id: req.workspace_id,
            id: req.id,
            expected_revision: req.expected_revision,
            reason: req.reason,
            superseded_by: req.superseded_by,
            author: Author::User,
            provenance,
        };
        host.memory.invalidate(input).await
    } else {
        let anchors = req.anchors.into_iter().map(|a| AnchorInput { root_name: a.root_name, rel_path: a.rel_path });
        let content = AddInput {
            workspace_id: req.workspace_id,
            kind,
            label: req.label,
            summary: req.summary,
            body: req.body,
            keywords: req.keywords,
            anchors: anchors.collect(),
            author: Author::User,
            provenance,
        };
        if op == Op::WRITE_ENTRY_OP_ADD {
            host.memory.add(content).await
        } else {
            host.memory.update(UpdateInput { id: req.id, expected_revision: req.expected_revision, content }).await
        }
    };
    let mut response = pb::WriteEntryResponse::default();
    *response.entry.get_or_insert_default() = wire::entry(written.map_err(refused)?);
    Ok(response)
}

async fn verify(host: Arc<MemoryHost>, caller: ClientKind, req: pb::VerifyEntryRequest) -> RpcResult<pb::VerifyEntryResponse> {
    let input = VerifyInput {
        workspace_id: req.workspace_id,
        id: req.id,
        expected_revision: req.expected_revision,
        provenance: Provenance { principal: word(caller).to_owned(), ..Provenance::default() },
    };
    let mut response = pb::VerifyEntryResponse::default();
    *response.entry.get_or_insert_default() = wire::entry(host.memory.verify(input).await.map_err(refused)?);
    Ok(response)
}

async fn restore(host: Arc<MemoryHost>, caller: ClientKind, req: pb::RestoreEntryRequest) -> RpcResult<pb::RestoreEntryResponse> {
    let input = RestoreInput {
        workspace_id: req.workspace_id,
        id: req.id,
        restore_revision: req.restore_revision,
        expected_revision: req.expected_revision,
        provenance: Provenance { principal: word(caller).to_owned(), ..Provenance::default() },
    };
    let mut response = pb::RestoreEntryResponse::default();
    *response.entry.get_or_insert_default() = wire::entry(host.memory.restore(input).await.map_err(refused)?);
    Ok(response)
}

async fn export(host: Arc<MemoryHost>, _: ClientKind, req: pb::ExportMemoryRequest) -> RpcResult<pb::ExportMemoryResponse> {
    let content = host.memory.export(&req.workspace_id).await.map_err(refused)?;
    Ok(pb::ExportMemoryResponse { content, ..Default::default() })
}

async fn preview(host: Arc<MemoryHost>, caller: ClientKind, req: pb::PreviewImportRequest) -> RpcResult<pb::PreviewImportResponse> {
    app_only(caller)?;
    if req.workspace_id.trim().is_empty() {
        return Err(invalid("workspace_id is required"));
    }
    if req.content.len() > EXPORT_MAX_BYTES {
        return Err(rpc_error(&Error::new(Code::MemoryImportInvalid, "memory import file exceeds 32 MiB limit")));
    }
    let preview = Arc::new(host.memory.preview(&req.workspace_id, req.content).await.map_err(refused)?);
    // The items of the answer are copies of the entries, which may be large.
    let shown = Arc::clone(&preview);
    let items = tokio::task::spawn_blocking(move || shown.items.iter().map(wire::item).collect())
        .await
        .map_err(|_| rpc_error(&Error::new(Code::Internal, "memory import preview task")))?;
    let id = host.ids.new_id().map_err(|err| rpc_error(&Error::wrap(Code::Internal, "generate memory import preview ID", err)))?;
    let mut response =
        pb::PreviewImportResponse { preview_id: id.clone(), workspace_name: preview.workspace_name.clone(), items, ..Default::default() };
    let exported = response.exported_at.get_or_insert_default();
    (exported.seconds, exported.nanos) = wire::stamp(preview.exported_at);
    host.previews.keep(id, req.workspace_id, preview, Time::from_system(host.clock.now())).map_err(refused)?;
    Ok(response)
}

async fn apply(host: Arc<MemoryHost>, caller: ClientKind, req: pb::ApplyImportRequest) -> RpcResult<pb::ApplyImportResponse> {
    let choices = req.choices.into_iter().map(wire::choice).collect::<RpcResult<Vec<_>>>()?;
    app_only(caller)?;
    let input = ApplyInput { workspace_id: req.workspace_id, principal: word(caller).to_owned(), import_file: req.import_file, choices };
    let applied = host.previews.apply(&host.memory, &req.preview_id, input).await.map_err(refused)?;
    let count = |n: u64| i32::try_from(n).unwrap_or(i32::MAX);
    Ok(pb::ApplyImportResponse {
        written: applied.written.into_iter().map(wire::entry).collect(),
        added: count(applied.added),
        updated: count(applied.updated),
        skipped: count(applied.skipped),
        ..Default::default()
    })
}

pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>) -> RpcResult<RpcRouter> {
    let router = unary(router, core, "ListEntries", list);
    let router = unary(router, core, "SearchEntries", search);
    let router = unary(router, core, "GetEntry", get);
    let router = unary(router, core, "GetEntryHistory", history);
    let router = unary(router, core, "WriteEntry", write);
    let router = unary(router, core, "VerifyEntry", verify);
    let router = unary(router, core, "RestoreEntry", restore);
    let router = unary(router, core, "ExportMemory", export);
    let router = unary(router, core, PREVIEW, preview);
    let mut router = unary(router, core, "ApplyImport", apply);
    let bounded = [
        "ListEntries",
        "SearchEntries",
        "GetEntry",
        "GetEntryHistory",
        "WriteEntry",
        "VerifyEntry",
        "RestoreEntry",
        "ExportMemory",
        "ApplyImport",
    ];
    for method in bounded {
        router = router.with_message_limit(SERVICE, method, REQUEST_MAX_BYTES)?;
    }
    router.with_message_limit(SERVICE, PREVIEW, IMPORT_MAX_BYTES)
}
