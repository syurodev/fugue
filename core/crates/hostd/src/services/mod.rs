//! One module per service. Each has `routes(router, core)`, which adds its RPCs to the router.

use std::sync::Arc;

use fugue_secretstore::SecretService;
use fugue_storage::Store;
use fugue_vault::Vault;

use crate::events::EventHub;
use crate::log::HostLogger;
use crate::state::HostState;

pub(crate) mod accounts;
pub(crate) mod appstate;
mod dedup;
mod gojson;
pub(crate) mod host;
pub(crate) mod interaction;
pub(crate) mod memory;
pub(crate) mod secrets;
pub(crate) mod snapshots;
pub(crate) mod transcript;
pub(crate) mod vault;
pub(crate) mod vendor;
pub(crate) mod workitems;
pub(crate) mod workspace;

#[cfg(test)]
#[path = "../tests/served/mod.rs"]
mod served;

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
}
