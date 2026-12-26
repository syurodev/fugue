//! `fugue.appstate.v1.AppStateService` and the durable `appstate` topic: the app's window layouts
//! and preferences, kept outside the vault so the app rebuilds its windows before it is unlocked.
//! Only the app client may use them. The port of `internal/app/appstate_service.go` and
//! `appstate_topic.go`.
//!
//! Every write runs as one job on the storage thread, which also publishes its event: events leave
//! in the order of the journal, also when the caller has gone away.
//!
//! Callers: `main`.

mod document;
mod store;
mod topic;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::UNIX_EPOCH;

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};
use fugue_proto::generated::fugue::appstate::v1::{
    DeleteWindowRequest, DeleteWindowResponse, GetPreferencesRequest, GetPreferencesResponse, ListWindowsRequest, ListWindowsResponse,
    PutPreferencesRequest, PutPreferencesResponse, PutWindowRequest, PutWindowResponse, SavedWindow,
};
use fugue_proto::generated::fugue::host::v1::ErrorDetail;
use fugue_rpc::{CallContext, RpcError, RpcResult, RpcRouter};
use fugue_storage::rusqlite::Connection;
use fugue_storage::Store;

use super::dedup::{fingerprint, Dedup, Fingerprint};
use super::Core;
use crate::errors::{refusal, rpc_error};
use crate::events::{Event, EventHub};
use crate::state::ClientKind;
use store::{Fault, Written};

const SERVICE: &str = "fugue.appstate.v1.AppStateService";
const TOPIC: &str = "appstate";
/// The largest legal request carries a 64 KiB layout.
const REQUEST_MAX_BYTES: usize = 96 * 1024;
const DEDUP_CAP: usize = 1024;

pub(crate) struct AppState {
    store: Arc<Store>,
    hub: Arc<EventHub>,
    clock: Arc<dyn Clock>,
    /// Locked only on the storage thread.
    dedup: Mutex<Dedup<u64>>,
}

/// One write of one document.
struct Command {
    id: String,
    request: Fingerprint,
    event: &'static str,
    window_id: String,
    /// What the client is told when the write is refused.
    failed: &'static str,
}

impl AppState {
    /// Registers the `appstate` topic. Called once, at start.
    pub(crate) fn open(store: Arc<Store>, hub: Arc<EventHub>, clock: Arc<dyn Clock>) -> Result<Arc<Self>, Error> {
        // Its snapshot holds every saved document, so it is read by who may call the methods.
        hub.register_app_only_durable(TOPIC, Arc::new(topic::Topic::new(Arc::clone(&store))))?;
        Ok(Arc::new(Self { store, hub, clock, dedup: Mutex::new(Dedup::new(DEDUP_CAP)) }))
    }

    fn now_ms(&self) -> i64 {
        self.clock.now().duration_since(UNIX_EPOCH).map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
    }

    /// Stores, journals and publishes `command` once. A retry of a success answers as it did.
    async fn write(
        self: &Arc<Self>,
        command: Command,
        apply: impl FnOnce(&mut Connection, i64) -> Result<Written, Fault> + Send + 'static,
    ) -> RpcResult<u64> {
        if command.id.is_empty() {
            return Err(rpc_error(&Error::new(Code::InvalidArgument, "command_id is required")));
        }
        let service = Arc::clone(self);
        let written = self
            .store
            .call(move |db| {
                let mut dedup = service.dedup.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(revision) = dedup.replay(&command.id, &command.request)? {
                    return Ok(Ok(revision));
                }
                Ok(match apply(db, service.now_ms()) {
                    Ok(written) => {
                        service.publish(&command, &written);
                        dedup.save(&command.id, command.request, written.revision);
                        Ok(written.revision)
                    }
                    Err(fault) => Err(refused(fault, command.failed)),
                })
            })
            .await
            .map_err(|err| rpc_error(&err))?;
        written
    }

    fn publish(&self, command: &Command, written: &Written) {
        let payload = topic::payload(command.event, &command.window_id, written.revision);
        // Only fails for an unregistered topic or a sequence of 0, which a journal never gives.
        let _unpublished = self.hub.publish(TOPIC, Event::new(command.event, payload).at(written.seq));
    }

    async fn list_windows(&self) -> RpcResult<ListWindowsResponse> {
        let windows = self.store.call(|db| store::windows(db)).await.map_err(|err| wrapped("list the saved windows", err))?;
        let windows = windows
            .into_iter()
            .map(|window| {
                let mut saved =
                    SavedWindow { window_id: window.window_id, revision: window.revision, layout: window.layout, ..Default::default() };
                let nanos = i32::try_from(window.updated_at_ms.rem_euclid(1000)).unwrap_or_default() * 1_000_000;
                fugue_proto::set_saved_window_updated_at(&mut saved, window.updated_at_ms.div_euclid(1000), nanos);
                saved
            })
            .collect();
        Ok(ListWindowsResponse { windows, ..Default::default() })
    }

    async fn preferences(&self) -> RpcResult<GetPreferencesResponse> {
        let found = self.store.call(|db| store::preferences(db)).await.map_err(|err| wrapped("read the app preferences", err))?;
        Ok(GetPreferencesResponse { revision: found.revision, preferences: found.document, ..Default::default() })
    }

    async fn put_window(self: &Arc<Self>, req: PutWindowRequest) -> RpcResult<PutWindowResponse> {
        let PutWindowRequest { command_id, window_id, expected_revision, layout, .. } = req;
        let request = request_fingerprint("window", &window_id, expected_revision, &layout);
        let command =
            Command { id: command_id, request, event: store::WINDOW_PUT, window_id: window_id.clone(), failed: "store the window layout" };
        let revision = self.write(command, move |db, now| store::put_window(db, &window_id, expected_revision, &layout, now)).await?;
        Ok(PutWindowResponse { revision, ..Default::default() })
    }

    async fn delete_window(self: &Arc<Self>, req: DeleteWindowRequest) -> RpcResult<DeleteWindowResponse> {
        let DeleteWindowRequest { command_id, window_id, expected_revision, .. } = req;
        let request = request_fingerprint("delete", &window_id, expected_revision, &[]);
        let command = Command {
            id: command_id,
            request,
            event: store::WINDOW_DELETED,
            window_id: window_id.clone(),
            failed: "delete the saved window",
        };
        self.write(command, move |db, now| store::delete_window(db, &window_id, expected_revision, now)).await?;
        Ok(DeleteWindowResponse::default())
    }

    async fn put_preferences(self: &Arc<Self>, req: PutPreferencesRequest) -> RpcResult<PutPreferencesResponse> {
        let PutPreferencesRequest { command_id, expected_revision, preferences, .. } = req;
        let request = request_fingerprint("preferences", "", expected_revision, &preferences);
        let command = Command {
            id: command_id,
            request,
            event: store::PREFERENCES_PUT,
            window_id: String::new(),
            failed: "store the app preferences",
        };
        let revision = self.write(command, move |db, now| store::put_preferences(db, expected_revision, &preferences, now)).await?;
        Ok(PutPreferencesResponse { revision, ..Default::default() })
    }
}

fn request_fingerprint(kind: &str, window_id: &str, expected: u64, document: &[u8]) -> Fingerprint {
    fingerprint(&[kind.as_bytes(), window_id.as_bytes(), expected.to_string().as_bytes(), document])
}

/// As the Go host words a failure: the code of the cause under the sentence of the operation.
fn wrapped(what: &'static str, cause: Error) -> RpcError {
    rpc_error(&Error::wrap(cause.code(), what, cause))
}

fn refused(fault: Fault, what: &'static str) -> RpcError {
    match fault {
        Fault::Coded(error) => wrapped(what, error),
        Fault::Conflict(current_revision) => {
            let error = Error::new(Code::AppStateRevisionConflict, what);
            refusal(&error, ErrorDetail { current_revision, ..Default::default() })
        }
    }
}

/// Only the app client kind, not even the app in the background.
fn require_app(core: &Core, ctx: CallContext) -> RpcResult<()> {
    let conn = ctx.conn_id().ok_or_else(|| rpc_error(&Error::new(Code::Internal, "the connection state is missing")))?;
    match core.state.require_leased(conn)? {
        ClientKind::App => Ok(()),
        _ => Err(rpc_error(&Error::new(Code::PermissionDenied, "only the app client may use the app state"))),
    }
}

/// Registers one unary method of the service for the app client.
fn route<Req, Res, F, Fut>(router: RpcRouter, core: &Arc<Core>, service: &Arc<AppState>, method: &str, handler: F) -> RpcResult<RpcRouter>
where
    Req: fugue_rpc::RpcMessage,
    Res: fugue_rpc::RpcMessage,
    F: Fn(Arc<AppState>, Req) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = RpcResult<Res>> + Send + 'static,
{
    let (core, service, handler) = (Arc::clone(core), Arc::clone(service), Arc::new(handler));
    router
        .route_unary(SERVICE, method, move |ctx, req: Req| {
            let (core, service, handler) = (Arc::clone(&core), Arc::clone(&service), Arc::clone(&handler));
            async move {
                require_app(&core, ctx)?;
                handler(service, req).await
            }
        })
        .with_message_limit(SERVICE, method, REQUEST_MAX_BYTES)
}

/// Adds the service to the router.
pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>, service: &Arc<AppState>) -> RpcResult<RpcRouter> {
    let router = route(router, core, service, "ListWindows", |service, _: ListWindowsRequest| async move { service.list_windows().await })?;
    let router = route(router, core, service, "PutWindow", |service, req| async move { service.put_window(req).await })?;
    let router = route(router, core, service, "DeleteWindow", |service, req| async move { service.delete_window(req).await })?;
    let router =
        route(router, core, service, "GetPreferences", |service, _: GetPreferencesRequest| async move { service.preferences().await })?;
    route(router, core, service, "PutPreferences", |service, req| async move { service.put_preferences(req).await })
}

#[cfg(test)]
mod tests;
