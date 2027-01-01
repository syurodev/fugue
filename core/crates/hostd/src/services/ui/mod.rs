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

use fugue_interaction::Outcome;
use fugue_platform::clock::{Clock, SystemClock};
use fugue_platform::ids::{IdGenerator, OsRandom, UuidV7};
use fugue_secretstore::SecretService;
use fugue_uiactions::{End, Results, Service, UiModule};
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

    /// The session ended: what was kept for it goes.
    pub(crate) fn end_session(&self, session_id: &str) {
        self.service.end_session(session_id);
    }

    /// The windows that watch.
    #[cfg(test)]
    pub(crate) fn watching(&self) -> usize {
        self.watchers.count()
    }
}

/// How the owner's outcome ends a request that was not started.
fn end_of(outcome: Outcome) -> Option<End> {
    match outcome {
        Outcome::Denied => Some(End::Declined),
        Outcome::Expired => Some(End::Expired),
        // A lock, a stop, the end of a session or of the host.
        Outcome::Cancelled | Outcome::Unavailable => Some(End::Withdrawn),
        // A start is the layer's own, and an action takes no other.
        Outcome::Started | Outcome::AllowedOnce | Outcome::AllowedSession | Outcome::Answered => None,
    }
}

/// The layer with no screen yet. Called once, at start.
pub(crate) fn open(core: &Core, stored: &Arc<SecretService>) -> Arc<UiHost> {
    let watchers = Arc::new(Watchers::default());
    let waiting = Arc::clone(&watchers);
    let results = Arc::new(Results::new(Arc::new(OsRandom)));
    let kept = Arc::clone(&results);
    // A lock drops what no window has taken yet, a draft was checked against an open vault, and
    // every result: its data was read with the vault open.
    core.vault.register_lock_guard(move |snapshot| {
        if snapshot.state != State::Unlocked {
            waiting.forget();
            kept.forget();
        }
    });
    let ports = HostPorts {
        transcripts: Arc::clone(&core.transcripts),
        stored: Arc::clone(stored),
        vault: core.vault.clone(),
        watchers: Arc::clone(&watchers),
        logger: Arc::clone(&core.logger),
        tokens: Arc::downgrade(core.vendors.tokens()),
        approvals: Arc::clone(&core.approvals),
        ids: ids(),
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let ui = Arc::new(UiHost { service: Service::new(Arc::new(ports), clock, ids(), results), watchers });
    // How an entry ended that the user did not start.
    let heard = Arc::downgrade(&ui);
    core.approvals.listen(Box::new(move |request_id, outcome| {
        if let (Some(ui), Some(end)) = (heard.upgrade(), end_of(outcome)) {
            ui.service.owner_ended(request_id, end);
        }
    }));
    // After the guard of the entries, which withdraws what waits: then every text goes.
    let held = Arc::downgrade(&ui);
    core.vault.register_lock_guard(move |snapshot| {
        if let Some(ui) = held.upgrade().filter(|_| snapshot.state != State::Unlocked) {
            ui.service.lock();
        }
    });
    ui
}

fn ids() -> Arc<dyn IdGenerator> {
    Arc::new(UuidV7::new(Arc::new(SystemClock), Arc::new(OsRandom)))
}
