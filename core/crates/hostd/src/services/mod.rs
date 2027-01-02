//! One module per service. Each has `routes(router, core)`, which adds its RPCs to the router.

use std::ffi::OsString;
use std::sync::Arc;

use fugue_rpc::RpcRouter;
use fugue_secretstore::SecretService;
use fugue_storage::Store;
use fugue_vault::Vault;
use tokio_util::task::TaskTracker;

use crate::events::EventHub;
use crate::log::HostLogger;
use crate::state::HostState;

pub(crate) mod accounts;
pub(crate) mod appstate;
pub(crate) mod database;
mod dedup;
mod gojson;
pub(crate) mod heavy;
pub(crate) mod host;
pub(crate) mod images;
pub(crate) mod interaction;
pub(crate) mod memory;
pub(crate) mod secrets;
pub(crate) mod sessiontools;
pub(crate) mod snapshots;
pub(crate) mod ssh;
pub(crate) mod transcript;
pub(crate) mod ui;
pub(crate) mod vault;
pub(crate) mod vendor;
pub(crate) mod workitems;
pub(crate) mod workspace;

#[cfg(test)]
#[path = "../tests/served/mod.rs"]
mod served;

/// Every RPC of the host. A service is routed here and nowhere else: the test of the session
/// principal calls every method of this router. The work item service is given back for the host
/// to stop; `env` is the environment the host started with, for its `gh`.
pub(crate) fn router(
    core: &Arc<Core>,
    app_state: &Arc<appstate::AppState>,
    env: &[(OsString, OsString)],
) -> Result<(RpcRouter, Arc<workitems::WorkItemHost>), String> {
    let router = RpcRouter::new().with_default_message_limit(crate::REQUEST_MAX_BYTES);
    // The screens an agent may open: one line for each module.
    let ui = core.ui.get_or_init(|| ui::open(core, &core.secrets));
    ui.register(database::ui_module(&core.database, &core.ssh))?;
    ui.register(ssh::ui_module(&core.ssh))?;
    ui.register(secrets::ui_module())?;
    // What the screens keep for a session goes with it. Set once: one router serves a host.
    let kept = Arc::clone(ui);
    let _ = core.vendors.on_end.set(Box::new(move |session| kept.end_session(session)));
    let heavy = heavy::HeavySlots::of(core);
    let router = host::routes(router, core, &heavy);
    let router = vault::routes(router, core);
    let router = transcript::routes(router, core, &core.transcripts);
    let router = secrets::routes(router, core).map_err(|e| format!("route the secrets: {e}"))?;
    let router = accounts::routes(router, core);
    let router = workspace::routes(router, core, &core.workspaces).map_err(|e| format!("route the workspaces: {e}"))?;
    let router = appstate::routes(router, core, app_state).map_err(|e| format!("route the app state: {e}"))?;
    let router = vendor::routes(router, core, &core.vendors).map_err(|e| format!("route the vendor sessions: {e}"))?;
    let router = interaction::routes(router, core).map_err(|e| format!("route the approvals: {e}"))?;
    let router = database::routes(router, core).map_err(|e| format!("route the database connections: {e}"))?;
    let router = memory::routes(router, core).map_err(|e| format!("route the workspace memory: {e}"))?;
    let (router, work_items) = workitems::mount(router, core, env)?;
    let router = sessiontools::routes(router, core, &heavy, ui).map_err(|e| format!("route the session tools: {e}"))?;
    let router = ssh::routes(router, core, &core.ssh);
    let router = ui::routes(router, core, ui).map_err(|e| format!("route the screen requests: {e}"))?;
    Ok((router, work_items))
}

/// What the services share. It lives as long as the host.
pub(crate) struct Core {
    pub(crate) state: Arc<HostState>,
    pub(crate) logger: Arc<HostLogger>,
    pub(crate) hub: Arc<EventHub>,
    #[allow(dead_code)]
    pub(crate) store: Arc<Store>,
    pub(crate) vault: Vault,
    pub(crate) transcripts: Arc<transcript::Transcripts>,
    pub(crate) secrets: Arc<SecretService>,
    pub(crate) accounts: Arc<accounts::VendorAccounts>,
    pub(crate) workspaces: Arc<workspace::WorkspaceHost>,
    pub(crate) vendors: Arc<vendor::VendorSessions>,
    pub(crate) approvals: Arc<interaction::Approvals>,
    pub(crate) memory: Arc<memory::MemoryHost>,
    pub(crate) database: Arc<fugue_database::Database>,
    pub(crate) ssh: Arc<ssh::SshConfigs>,
    /// Made by [`router`], which registers the screens.
    pub(crate) ui: std::sync::OnceLock<Arc<ui::UiHost>>,
    /// The work item creates under way: each goes on without its caller.
    pub(crate) work_items: TaskTracker,
}
