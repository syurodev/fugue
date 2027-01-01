//! Purpose: the wiring of `fugue-uiactions`: its ports over the host, the calls of the app and the
//! windows that watch. The rules of the layer are at the head of that crate.
//! Owner: Fugue core maintainers (FUG-727).
//! Callers: `services::router` registers the screens and routes the service; the session tools ask
//! through [`UiHost::service`].

mod ports;
mod rpc;
mod watchers;
mod wire;

use std::sync::Arc;

use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{OsRandom, UuidV7};
use fugue_secretstore::SecretService;
use fugue_uiactions::{Service, UiModule};
use fugue_vault::State;

use self::ports::HostPorts;
use self::watchers::Watchers;
use super::Core;

pub(crate) use rpc::routes;

#[cfg(test)]
mod tests;

pub(crate) struct UiHost {
    pub(crate) service: Service,
    watchers: Arc<Watchers>,
}

impl UiHost {
    /// Takes the screens of one module. A rule it breaks stops the host at its start.
    pub(crate) fn register(&self, module: Arc<dyn UiModule>) -> Result<(), String> {
        self.service.register(module).map_err(|error| format!("register the screens: {error}"))
    }

    /// The windows that watch.
    #[cfg(test)]
    pub(crate) fn watching(&self) -> usize {
        self.watchers.count()
    }
}

/// The layer with no screen yet. Called once, at start.
pub(crate) fn open(core: &Core, stored: &Arc<SecretService>) -> Arc<UiHost> {
    let watchers = Arc::new(Watchers::default());
    let waiting = Arc::clone(&watchers);
    // A lock drops what no window has taken yet: a draft was checked against an open vault.
    core.vault.register_lock_guard(move |snapshot| {
        if snapshot.state != State::Unlocked {
            waiting.forget();
        }
    });
    let ports = HostPorts {
        transcripts: Arc::clone(&core.transcripts),
        stored: Arc::clone(stored),
        vault: core.vault.clone(),
        watchers: Arc::clone(&watchers),
        logger: Arc::clone(&core.logger),
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7::new(Arc::clone(&clock), Arc::new(OsRandom)));
    Arc::new(UiHost { service: Service::new(Arc::new(ports), clock, ids), watchers })
}
