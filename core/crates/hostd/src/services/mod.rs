//! One module per service. Each has `routes(router, core)`, which adds its RPCs to the router.

use std::sync::Arc;

use fugue_storage::Store;
use fugue_vault::Vault;

use crate::events::EventHub;
use crate::log::HostLogger;
use crate::state::HostState;

pub(crate) mod host;

/// What the services share. It lives as long as the host.
pub(crate) struct Core {
    pub(crate) state: Arc<HostState>,
    pub(crate) logger: Arc<HostLogger>,
    pub(crate) hub: Arc<EventHub>,
    #[allow(dead_code)]
    pub(crate) store: Arc<Store>,
    #[allow(dead_code)]
    pub(crate) vault: Vault,
}
