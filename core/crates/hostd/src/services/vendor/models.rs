//! The vendor's model listing, kept for a while: what an effort change and a model change are
//! checked against. The port of the cache of `vendor_models.go`, for the machine's own login, the
//! only account served. A listing is untrusted data and is never logged.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_vendor_contract::composer::Listing;
use fugue_vendor_contract::{AccountHome, Adapter, LoginState};
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::config::LogLevel;
use crate::log::HostLogger;

/// How long one listing stays fresh.
const TTL: Duration = Duration::from_secs(600);
/// How long a change waits for a listing that is not kept yet; without it the vendor judges the
/// level itself.
const WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct State {
    listing: Option<(Instant, Arc<Listing>)>,
    /// Closed by the listing under way when it ends.
    flight: Option<watch::Receiver<()>>,
}

#[derive(Default)]
pub(super) struct Listings {
    state: Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn list(adapter: &dyn Adapter) -> Listing {
    let unavailable = |reason: &str| Listing { unavailable_reason: reason.to_owned(), ..Listing::default() };
    let home = AccountHome::default();
    let probed = adapter.probe(&home, &CancellationToken::new()).await;
    match probed {
        Err(_) => unavailable("failed"),
        Ok(probe) if probe.login == LoginState::LoggedOut => unavailable("logged_out"),
        Ok(probe) if !probe.capability.model_list => unavailable("listing_unsupported"),
        Ok(_) => match adapter.list_models(&home).await {
            Ok(models) => Listing { models, ..Listing::default() },
            Err(_) => unavailable("failed"),
        },
    }
}

/// What one listing came to: the reason of a failure, the count and the time, never a name.
fn report(logger: &HostLogger, listing: &Listing, started: Instant) {
    let reason = listing.unavailable_reason.as_str();
    let (level, reason) = if reason.is_empty() { (LogLevel::Info, "none") } else { (LogLevel::Warn, reason) };
    let (models, elapsed) = (listing.models.len(), started.elapsed().as_millis());
    logger.log(level, &format!("vendor model listing ended reason={reason} models={models} elapsed_ms={elapsed}"));
}

impl Listings {
    /// [`Listings::within`] for a change of the session.
    pub(super) async fn get(&self, adapter: &Arc<dyn Adapter>, logger: &Arc<HostLogger>) -> Option<Arc<Listing>> {
        self.within(adapter, logger, WAIT).await
    }

    /// The kept listing, started again when it is old. One listing runs at a time, detached from
    /// its callers. `None` when none is kept and the one under way takes longer than `wait`.
    pub(super) async fn within(&self, adapter: &Arc<dyn Adapter>, logger: &Arc<HostLogger>, wait: Duration) -> Option<Arc<Listing>> {
        let mut ended = {
            let mut state = lock(&self.state);
            if let Some((at, listing)) = &state.listing {
                if at.elapsed() < TTL {
                    return Some(Arc::clone(listing));
                }
            }
            let flight = match &state.flight {
                Some(flight) => flight.clone(),
                None => {
                    let (done, flight) = watch::channel(());
                    state.flight = Some(flight.clone());
                    let (shared, adapter, logger) = (Arc::clone(&self.state), Arc::clone(adapter), Arc::clone(logger));
                    tokio::spawn(async move {
                        let started = Instant::now();
                        let listing = Arc::new(list(adapter.as_ref()).await);
                        report(&logger, &listing, started);
                        let mut state = lock(&shared);
                        state.listing = Some((Instant::now(), listing));
                        state.flight = None;
                        drop(state);
                        drop(done);
                    });
                    flight
                }
            };
            // An old listing answers at once, saying that another is on its way.
            if let Some((_, listing)) = &state.listing {
                return Some(Arc::new(Listing { refreshing: true, ..(**listing).clone() }));
            }
            flight
        };
        // The sender is dropped when the listing ends, also by a panic.
        let _ = tokio::time::timeout(wait, ended.changed()).await;
        lock(&self.state).listing.as_ref().map(|(_, listing)| Arc::clone(listing))
    }
}
