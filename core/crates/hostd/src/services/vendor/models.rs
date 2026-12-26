//! The vendor's model listing of each account, kept for a while: what the model menus offer and
//! what an effort change and a model change are checked against. The port of the cache of
//! `vendor_models.go`. A listing is untrusted data and is never logged.
//!
//! One entry for each account that was asked for, and an account is one the configuration names,
//! so the entries are bounded by the accounts.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::composer::Listing;
use fugue_vendor_contract::{AccountHome, Adapter, LoginState, DEFAULT_ACCOUNT_ID};
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::account::named;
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
    /// The accounts a read has a look under way for.
    looking: Arc<Mutex<HashSet<String>>>,
}

/// The account one listing is of.
pub(super) struct Of<'a> {
    pub(super) adapter: &'a Arc<dyn Adapter>,
    pub(super) logger: &'a Arc<HostLogger>,
    pub(super) account: String,
    pub(super) home: AccountHome,
}

fn lock<T>(kept: &Mutex<T>) -> MutexGuard<'_, T> {
    kept.lock().unwrap_or_else(PoisonError::into_inner)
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
        // An extra account whose CLI would run on a key or a helper has no sign-in of its own.
        // Nor is one listed on for which the status command tells nothing.
        Ok(probe) if !home.config_dir.is_empty() && !probe.own_sign_in => {
            unavailable(if probe.login == LoginState::LoggedIn { "logged_out" } else { "failed" })
        }
        Ok(probe) if !probe.capability.model_list => unavailable("listing_unsupported"),
        Ok(_) => match adapter.list_models(home).await {
            Ok(models) => Listing { models, ..Listing::default() },
            Err(err) => unavailable(reason(err.code())),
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

/// Ends one flight, also when the listing panics: a flight left behind would never run again.
struct Flight {
    accounts: Arc<Mutex<HashMap<String, State>>>,
    account: String,
    listed: Option<Arc<Listing>>,
    /// Dropped after the entry is written, which wakes the callers that wait.
    _done: watch::Sender<()>,
}

impl Flight {
    fn with(mut self, listing: Arc<Listing>) {
        self.listed = Some(listing);
    }
}

impl Drop for Flight {
    fn drop(&mut self) {
        let mut accounts = lock(&self.accounts);
        let state = accounts.entry(std::mem::take(&mut self.account)).or_default();
        if let Some(listed) = self.listed.take() {
            state.listing = Some((Instant::now(), listed));
        }
        state.flight = None;
    }
}

/// A look for the listing of one account that runs behind a read.
struct Look {
    looking: Arc<Mutex<HashSet<String>>>,
    account: String,
}

impl Drop for Look {
    fn drop(&mut self) {
        lock(&self.looking).remove(&self.account);
    }
}

impl Listings {
    /// The one look of `account`, unless one runs.
    fn look(&self, account: &str) -> Option<Look> {
        let new = lock(&self.looking).insert(account.to_owned());
        new.then(|| Look { looking: Arc::clone(&self.looking), account: account.to_owned() })
    }

    /// The kept listing of `account` as it is, and whether it is still fresh.
    fn kept(&self, account: &str) -> (Option<Arc<Listing>>, bool) {
        match lock(&self.accounts).get(account).and_then(|state| state.listing.as_ref()) {
            Some((at, listing)) => (Some(Arc::clone(listing)), at.elapsed() < TTL),
            None => (None, false),
        }
    }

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
                if at.elapsed() < TTL && !refresh && state.flight.is_none() {
                    return Some(Arc::clone(listing));
                }
            }
            let flight = match &state.flight {
                Some(flight) => flight.clone(),
                None => {
                    let (done, flight) = watch::channel(());
                    state.flight = Some(flight.clone());
                    let ending = Flight { accounts: Arc::clone(&self.accounts), account: account.clone(), listed: None, _done: done };
                    let (adapter, logger) = (Arc::clone(adapter), Arc::clone(logger));
                    tokio::spawn(async move {
                        let started = Instant::now();
                        let listing = Arc::new(list(adapter.as_ref(), &home).await);
                        report(&logger, &listing, started);
                        ending.with(listing);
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

    /// The listing for a read that waits for nothing, the account's files included: what is kept,
    /// with another started behind it. The machine's own login has no file to look at.
    pub(super) async fn listing_shown(self: &Arc<Self>, account: &str) -> Option<Arc<Listing>> {
        let account = named(account);
        if account == DEFAULT_ACCOUNT_ID {
            return self.listing_for(account, Duration::ZERO).await;
        }
        let (kept, fresh) = self.listings.kept(account);
        // One look at a time: a home that hangs must not gather a task for every read.
        if let Some(look) = (!fresh).then(|| self.listings.look(account)).flatten() {
            let service = Arc::clone(self);
            tokio::spawn(async move {
                service.listing_for(&look.account, Duration::ZERO).await;
            });
        }
        kept
    }
}
