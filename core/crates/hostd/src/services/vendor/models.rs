//! The vendor's model listing of each account, kept for a while: what the model menus offer and
//! what an effort change and a model change are checked against. The port of the cache of
//! `vendor_models.go`. A listing is untrusted data and is never logged.
//!
//! One entry for each account that was asked for, and an account is one the configuration names,
//! so the entries are bounded by the accounts.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::composer::Listing;
use fugue_vendor_contract::{AccountHome, Adapter, LoginState};
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::VendorSessions;
use crate::config::LogLevel;
use crate::log::HostLogger;

/// How long one listing stays fresh.
const TTL: Duration = Duration::from_secs(600);
/// How long a change waits for a listing that is not kept yet; without it the vendor judges the
/// level itself.
pub(super) const WAIT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct State {
    listing: Option<(Instant, Arc<Listing>)>,
    /// Closed by the listing under way when it ends.
    flight: Option<watch::Receiver<()>>,
}

#[derive(Default)]
pub(super) struct Listings {
    accounts: Arc<Mutex<HashMap<String, State>>>,
}

/// The account one listing is of.
pub(super) struct Of<'a> {
    pub(super) adapter: &'a Arc<dyn Adapter>,
    pub(super) logger: &'a Arc<HostLogger>,
    pub(super) account: String,
    pub(super) home: AccountHome,
}

fn lock(accounts: &Mutex<HashMap<String, State>>) -> MutexGuard<'_, HashMap<String, State>> {
    accounts.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The reason the Host API gives for a listing that failed.
fn reason(code: Code) -> &'static str {
    match code {
        Code::NotFound => "not_installed",
        Code::DeadlineExceeded => "timeout",
        _ => "failed",
    }
}

async fn list(adapter: &dyn Adapter, home: &AccountHome) -> Listing {
    let unavailable = |reason: &str| Listing { unavailable_reason: reason.to_owned(), ..Listing::default() };
    let probed = adapter.probe(home, &CancellationToken::new()).await;
    match probed {
        // Only a missing CLI is told apart before the listing, as the Go host does.
        Err(err) if err.code() == Code::NotFound => unavailable("not_installed"),
        Err(_) => unavailable("failed"),
        Ok(probe) if probe.login == LoginState::LoggedOut => unavailable("logged_out"),
        Ok(probe) if !probe.capability.model_list => unavailable("listing_unsupported"),
        Ok(_) => match adapter.list_models(home).await {
            Ok(models) => Listing { models, ..Listing::default() },
            Err(err) => unavailable(reason(err.code())),
        },
    }
}

/// What one listing came to: the reason of a failure, the count and the time, never a name.
fn report(logger: &HostLogger, account: &str, listing: &Listing, started: Instant) {
    let reason = listing.unavailable_reason.as_str();
    let (level, reason) = if reason.is_empty() { (LogLevel::Info, "none") } else { (LogLevel::Warn, reason) };
    let (models, elapsed) = (listing.models.len(), started.elapsed().as_millis());
    let line = format!("vendor model listing ended account_id={account} reason={reason} models={models} elapsed_ms={elapsed}");
    logger.log(level, &line);
}

impl Listings {
    /// The kept listing of one account, started again when it is old or `refresh` asks. One
    /// listing of an account runs at a time, detached from its callers. A kept one answers at
    /// once, saying whether another is on its way. `None` when none is kept and the one under way
    /// takes longer than `wait`.
    pub(super) async fn within(&self, of: Of<'_>, refresh: bool, wait: Duration) -> Option<Arc<Listing>> {
        let Of { adapter, logger, account, home } = of;
        let mut ended = {
            let mut accounts = lock(&self.accounts);
            let state = accounts.entry(account.clone()).or_default();
            if let Some((at, listing)) = &state.listing {
                if at.elapsed() < TTL && !refresh {
                    return Some(Arc::clone(listing));
                }
            }
            let flight = match &state.flight {
                Some(flight) => flight.clone(),
                None => {
                    let (done, flight) = watch::channel(());
                    state.flight = Some(flight.clone());
                    let (shared, adapter, logger) = (Arc::clone(&self.accounts), Arc::clone(adapter), Arc::clone(logger));
                    let account = account.clone();
                    tokio::spawn(async move {
                        let started = Instant::now();
                        let listing = Arc::new(list(adapter.as_ref(), &home).await);
                        report(&logger, &account, &listing, started);
                        let mut accounts = lock(&shared);
                        let state = accounts.entry(account).or_default();
                        state.listing = Some((Instant::now(), listing));
                        state.flight = None;
                        drop(accounts);
                        drop(done);
                    });
                    flight
                }
            };
            if let Some((_, listing)) = &state.listing {
                return Some(Arc::new(Listing { refreshing: true, ..(**listing).clone() }));
            }
            flight
        };
        // The sender is dropped when the listing ends, also by a panic.
        let _ = tokio::time::timeout(wait, ended.changed()).await;
        lock(&self.accounts).get(&account)?.listing.as_ref().map(|(_, listing)| Arc::clone(listing))
    }
}

impl VendorSessions {
    /// The listing of the account a session or a draft runs on; none when that account may not
    /// be used, never another account's.
    pub(super) async fn listing_for(&self, account: &str, wait: Duration) -> Option<Arc<Listing>> {
        let (account, home) = self.account_home(account).await.ok()?;
        self.listings.within(Of { adapter: &self.adapter, logger: &self.logger, account, home }, false, wait).await
    }
}
