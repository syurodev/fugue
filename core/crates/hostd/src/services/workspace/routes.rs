//! Which method calls what, who may call it and how large its request may be.
//!
//! `CreateWorkspaceFile` is not served: it makes the `.sql` query files of the database module,
//! which is not ported.

use std::future::Future;
use std::sync::Arc;

use fugue_rpc::{RpcMessage, RpcResult, RpcRouter};

use super::{Caller, WorkspaceHost};
use crate::services::Core;

const SERVICE: &str = "fugue.workspace.v1.WorkspaceService";
const REQUEST_MAX_BYTES: usize = 256 * 1024;
/// A file of 1 MiB and its envelope, or 256 paths.
const FILE_REQUEST_MAX_BYTES: usize = (1024 + 64) * 1024;

/// Who may call a method.
#[derive(Clone, Copy)]
enum Who {
    /// Every client on this machine.
    Local,
    /// Only the app; others are told this.
    App(&'static str),
}

const FILES: Who = Who::App("only the app client may read workspace files");
const PATCH: Who = Who::App("only the app client may patch workspace configuration");

struct Routes<'a> {
    router: RpcRouter,
    core: &'a Arc<Core>,
    host: &'a Arc<WorkspaceHost>,
}

impl Routes<'_> {
    fn add<Req, Res, Fut>(
        mut self,
        method: &str,
        who: Who,
        limit: usize,
        handler: fn(Arc<WorkspaceHost>, Caller, Req) -> Fut,
    ) -> RpcResult<Self>
    where
        Req: RpcMessage,
        Res: RpcMessage,
        Fut: Future<Output = RpcResult<Res>> + Send + 'static,
    {
        let (state, host) = (Arc::clone(&self.core.state), Arc::clone(self.host));
        self.router = self
            .router
            .route_unary(SERVICE, method, move |ctx, req: Req| {
                let (state, host) = (Arc::clone(&state), Arc::clone(&host));
                async move {
                    let caller = Caller::of(&state, ctx)?;
                    if let Who::App(message) = who {
                        caller.app(message)?;
                    }
                    handler(host, caller, req).await
                }
            })
            .with_message_limit(SERVICE, method, limit)?;
        Ok(self)
    }
}

/// Adds the service to the router.
pub(crate) fn routes(router: RpcRouter, core: &Arc<Core>, host: &Arc<WorkspaceHost>) -> RpcResult<RpcRouter> {
    type Host = WorkspaceHost;
    let (small, large) = (REQUEST_MAX_BYTES, FILE_REQUEST_MAX_BYTES);
    let routes = Routes { router, core, host }
        .add("CreateWorkspace", Who::Local, small, Host::create)?
        .add("ListWorkspaces", Who::Local, small, Host::list)?
        .add("GetWorkspace", Who::Local, small, Host::get)?
        .add("GetEffectiveConfig", Who::Local, small, Host::effective)?
        .add("ValidateConfig", Who::Local, small, Host::validate)?
        .add("UpdateWorkspaceConfig", Who::Local, small, Host::update)?
        .add("PatchWorkspaceConfig", PATCH, small, Host::patch)?
        .add("ConfirmWorkspaceConfig", Who::Local, small, Host::confirm)?
        .add("RejectWorkspaceConfig", Who::Local, small, Host::reject)?
        .add("AddRoot", Who::Local, small, Host::add_root)?
        .add("RemoveRoot", Who::Local, small, Host::remove_root)?
        .add("UpdateRoot", Who::Local, small, Host::update_root)?
        .add("DeleteWorkspace", Who::Local, small, Host::delete)?
        .add("ReadWorkspaceFile", FILES, small, Host::read_file)?
        .add("ListWorkspaceDir", FILES, small, Host::list_dir)?
        .add("ReadLocalImage", FILES, small, Host::read_image)?
        .add("ReadLocalFile", FILES, small, Host::read_local_file)?
        .add("WriteWorkspaceFile", FILES, large, Host::write_file)?
        .add("SetOpenFiles", FILES, large, Host::set_open_files)?
        .add("FindWorkspaceFiles", FILES, small, Host::find_files)?
        .add("ReadTurnBaseline", FILES, small, Host::turn_baseline)?;
    Ok(routes.router)
}
