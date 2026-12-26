//! `fugue.workitems.v1.WorkItemService` and the durable `workitems` topic over
//! `fugue-workitems`, which holds the rules and the stored form: the port of the work item half
//! of `internal/app` and `internal/hostapi`. The crate authorizes nothing; who may call is
//! decided in `rpc`.
//!
//! Not here: what fills an item from outside. No session observer links sessions to items, no
//! pull request is read and nothing asks a tracker, so an answer holds what is stored.
//!
//! Callers: `services::router`.

mod create;
mod link;
mod roots;
mod rpc;
mod topic;
mod wire;

use std::sync::Arc;

use fugue_platform::clock::SystemClock;
use fugue_platform::errcode::Error;
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_rpc::RpcRouter;
use fugue_vault::Vault;
use fugue_workitems::{Parts, RootCheck, RootChecker, WorkItems};
use tokio_util::task::TaskTracker;

use crate::services::transcript::Transcripts;
use crate::services::workspace::WorkspaceHost;
use crate::services::Core;

/// The work items of the host and what their calls read of the other services.
pub(crate) struct WorkItemHost {
    items: WorkItems,
    workspaces: Arc<WorkspaceHost>,
    transcripts: Arc<Transcripts>,
    /// Says whether it locked while an answer was made.
    vault: Vault,
    creates: create::Creates,
    /// The host waits for these before it closes the store.
    tasks: TaskTracker,
}

/// The roots of the workspaces as the workspace service reads them.
struct Roots(Arc<WorkspaceHost>);

impl RootChecker for Roots {
    fn has_root<'a>(&'a self, workspace_id: &'a str, root_name: &'a str) -> RootCheck<'a> {
        Box::pin(self.0.has_root(workspace_id, root_name))
    }
}

/// The work items over the services of `core`, with no topic registered.
fn unregistered(core: &Core) -> WorkItemHost {
    let clock = Arc::new(SystemClock);
    let items = WorkItems::new(Parts {
        store: Arc::clone(&core.store),
        vault: core.vault.clone(),
        ids: Arc::new(UuidV7::new(clock.clone(), Arc::new(OsRandom))),
        clock,
        roots: Arc::new(Roots(Arc::clone(&core.workspaces))),
        events: Arc::new(topic::Published::new(Arc::clone(&core.hub), Arc::clone(&core.logger))),
    });
    WorkItemHost {
        items,
        workspaces: Arc::clone(&core.workspaces),
        transcripts: Arc::clone(&core.transcripts),
        vault: core.vault.clone(),
        creates: create::Creates::default(),
        tasks: core.work_items.clone(),
    }
}

/// Registers the `workitems` topic. Called once, at start.
fn open(core: &Core) -> Result<Arc<WorkItemHost>, Error> {
    let host = unregistered(core);
    topic::register(&core.hub, host.items.clone())?;
    Ok(Arc::new(host))
}

/// Opens the work items and adds their topic and their calls.
pub(crate) fn mount(router: RpcRouter, core: &Arc<Core>) -> Result<RpcRouter, String> {
    let host = open(core).map_err(|e| format!("open the work items: {e}"))?;
    rpc::routes(router, core, &host).map_err(|e| format!("route the work items: {e}"))
}
