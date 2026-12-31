//! `fugue.workitems.v1.WorkItemService` and the durable `workitems` topic over
//! `fugue-workitems`, which holds the rules and the stored form: the port of the work item half
//! of `internal/app` and `internal/hostapi`. The crate authorizes nothing; who may call is
//! decided in `rpc`.
//!
//! What fills an item from outside is here too: `observer` takes what the sessions say from the
//! transcript and `link_rules` links by it; `refresh` reads the pull requests with the user's
//! `gh` (`gh`, `pr`, `matching`). Nothing asks a tracker, so no Jira credential is used.
//!
//! The pull requests a vendor session created are here as well (`created`, `session_pulls`): they
//! share the transcript's observer and the one `gh` (FUG-685).
//!
//! Callers: `services::router`.

mod create;
mod created;
mod gh;
mod link;
mod link_rules;
mod matching;
mod observer;
mod pr;
mod refresh;
mod roots;
mod rpc;
mod session_pulls;
mod shown;
mod sign_in;
mod topic;
mod wire;

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::errcode::Error;
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_proto::generated::fugue::workitems::v1 as pb;
use fugue_rpc::RpcRouter;
use fugue_transcript::Item;
use fugue_vault::Vault;
use fugue_workitems::{Parts, RootCheck, RootChecker, WorkItems};
use tokio_util::task::TaskTracker;

use crate::services::transcript::{Committed, Masker, Transcripts};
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
    prs: refresh::Refresher,
    observer: Arc<observer::Observer>,
    pulls: Arc<session_pulls::SessionPulls>,
    /// What the transcript tells of committed items, held here since it holds it weakly.
    watchers: Arc<Watchers>,
}

/// The one observer the transcript takes, for both who watch it.
struct Watchers {
    observer: Arc<observer::Observer>,
    pulls: Arc<session_pulls::SessionPulls>,
}

impl Committed for Watchers {
    fn committed(&self, session: &str, item: &Item) {
        self.observer.committed(session, item);
        self.pulls.committed(session, item);
    }
}

/// The roots of the workspaces as the workspace service reads them.
struct Roots(Arc<WorkspaceHost>);

impl RootChecker for Roots {
    fn has_root<'a>(&'a self, workspace_id: &'a str, root_name: &'a str) -> RootCheck<'a> {
        Box::pin(self.0.has_root(workspace_id, root_name))
    }
}

/// The work items over the services of `core`, with nothing registered. `env` is the host's
/// environment, `clock` says how old a pull request is and `limits` how long `gh` may take.
fn assemble(core: &Core, env: &[(OsString, OsString)], clock: Arc<dyn Clock>, limits: gh::Limits) -> WorkItemHost {
    let stored_at = Arc::new(SystemClock);
    let items = WorkItems::new(Parts {
        store: Arc::clone(&core.store),
        vault: core.vault.clone(),
        ids: Arc::new(UuidV7::new(stored_at.clone(), Arc::new(OsRandom))),
        clock: stored_at,
        roots: Arc::new(Roots(Arc::clone(&core.workspaces))),
        events: Arc::new(topic::Published::new(Arc::clone(&core.hub), Arc::clone(&core.logger))),
    });
    let linker = Arc::new(link_rules::Linker {
        items: items.clone(),
        workspaces: Arc::clone(&core.workspaces),
        transcripts: Arc::clone(&core.transcripts),
        vault: core.vault.clone(),
        logger: Arc::clone(&core.logger),
    });
    let gh = Arc::new(gh::Gh::new(env, core.accounts.processes().clone(), limits));
    gh.unlocked_by(core.vault.clone(), Arc::clone(&clock), Arc::clone(&core.transcripts), Arc::clone(&core.logger));
    let observer = Arc::new(observer::Observer::start(Arc::clone(&linker)));
    let signins = Arc::new(sign_in::SignIn::new(Arc::clone(&gh), Arc::clone(&clock)));
    let pulls =
        Arc::new(session_pulls::SessionPulls::start(core, Arc::clone(&gh), Arc::clone(&signins), Arc::clone(&clock), limits.refresh));
    WorkItemHost {
        items,
        workspaces: Arc::clone(&core.workspaces),
        transcripts: Arc::clone(&core.transcripts),
        vault: core.vault.clone(),
        creates: create::Creates::default(),
        tasks: core.work_items.clone(),
        prs: refresh::Refresher::start(linker, gh, signins, clock, limits.refresh),
        watchers: Arc::new(Watchers { observer: Arc::clone(&observer), pulls: Arc::clone(&pulls) }),
        observer,
        pulls,
    }
}

/// What the tests of the calls use: no `gh`, and nothing registered.
#[cfg(test)]
fn unregistered(core: &Core) -> WorkItemHost {
    assemble(core, &[], Arc::new(SystemClock), gh::Limits::waiting(gh::WAIT))
}

/// Registers the `workitems` topic and the observer of the transcript. Called once, at start.
fn open(core: &Core, env: &[(OsString, OsString)]) -> Result<Arc<WorkItemHost>, Error> {
    let host = assemble(core, env, Arc::new(SystemClock), gh::Limits::waiting(gh::WAIT));
    topic::register(&core.hub, host.items.clone(), core.transcripts.mask(), core.vault.clone())?;
    let observer: Arc<dyn Committed> = host.watchers.clone();
    core.transcripts.on_commit(Arc::downgrade(&observer));
    Ok(Arc::new(host))
}

/// Opens the work items and adds their topic and their calls. [`WorkItemHost::close`] ends what
/// the second value runs.
pub(crate) fn mount(router: RpcRouter, core: &Arc<Core>, env: &[(OsString, OsString)]) -> Result<(RpcRouter, Arc<WorkItemHost>), String> {
    let host = open(core, env).map_err(|e| format!("open the work items: {e}"))?;
    let router = rpc::routes(router, core, &host).map_err(|e| format!("route the work items: {e}"))?;
    Ok((router, host))
}

impl WorkItemHost {
    /// Ends the refresh and its `gh` and finishes what the observer has waiting. Call once the sessions
    /// have ended, before the transcripts and the store close.
    pub(crate) async fn close(&self, deadline: Duration) {
        self.pulls.close(deadline).await;
        self.prs.close(deadline).await;
        self.observer.close(deadline).await;
    }

    /// The masker, with the values of the present unlock read into it. While they cannot be,
    /// it withholds every text.
    async fn mask(&self) -> Arc<dyn Masker> {
        let mask = self.transcripts.mask();
        let _ = mask.ready().await;
        mask
    }

    /// What `make` turns into a message under `mask`, as of a locked vault unless it stayed
    /// unlocked from `under` to the end of the making. `under` is the vault as it was before what
    /// the message is made of was read: a lock since then leaves the content in memory, and takes
    /// the protected values out of the mask.
    fn masked<T: wire::Sealed>(&self, under: &fugue_vault::Snapshot, mask: &dyn Masker, make: impl FnOnce(&dyn Masker) -> T) -> T {
        let mut made = make(mask);
        // Looked at after masking.
        if under.state != fugue_vault::State::Unlocked || self.vault.snapshot() != *under {
            made.seal_off();
        }
        made
    }

    /// The pull requests of an item as a client is shown them; [`WorkItemHost::masked`] takes
    /// their titles out of an answer of a locked vault.
    fn pull_requests(&self, item_id: &str, mask: &dyn Masker) -> Vec<pb::WorkItemPullRequest> {
        self.prs.of(item_id).iter().filter_map(|pr| wire::pull_request(pr, mask)).collect()
    }
}

#[cfg(test)]
mod tests;
