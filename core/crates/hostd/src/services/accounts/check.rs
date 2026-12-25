//! A check runs a vendor's own version and login status commands and records what they said:
//! the port of `internal/app/vendor_check.go`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fugue_platform::errcode::Code;
use fugue_vendor_contract::{AccountHome, Accounts, Adapter, CheckOutcome, LoginState};
use futures::future::{BoxFuture, Shared};
use futures::FutureExt;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

use crate::config::LogLevel;
use crate::log::HostLogger;

/// A CLI that stalls ends as a failed check.
const CHECK_LIMIT: Duration = Duration::from_secs(10);

type Flight = Shared<BoxFuture<'static, CheckOutcome>>;

pub(super) struct Checks {
    adapters: HashMap<String, Arc<dyn Adapter>>,
    registry: Arc<Accounts>,
    logger: Arc<HostLogger>,
    /// The check of each vendor under way, which concurrent callers share.
    flights: Mutex<HashMap<String, Flight>>,
    tasks: TaskTracker,
    stop: CancellationToken,
}

impl Checks {
    pub(super) fn new(
        adapters: HashMap<String, Arc<dyn Adapter>>,
        registry: Arc<Accounts>,
        logger: Arc<HostLogger>,
        tasks: TaskTracker,
        stop: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self { adapters, registry, logger, flights: Mutex::default(), tasks, stop })
    }

    fn flights(&self) -> MutexGuard<'_, HashMap<String, Flight>> {
        self.flights.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Joins the vendor's check under way, or starts one. It runs on a task of its own: a caller
    /// that gives up cancels it for nobody.
    pub(super) fn shared(self: &Arc<Self>, vendor: &str) -> Flight {
        let mut flights = self.flights();
        if let Some(flight) = flights.get(vendor) {
            return flight.clone();
        }
        let (checks, name) = (Arc::clone(self), vendor.to_owned());
        // Spawned under the lock, so it cannot leave the map before it is in it.
        let task = self.tasks.spawn(async move {
            let (outcome, _) = checks.probe(&name).await;
            checks.flights().remove(&name);
            outcome
        });
        let flight = task.map(|ended| ended.unwrap_or(CheckOutcome::Failed)).boxed().shared();
        flights.insert(vendor.to_owned(), flight.clone());
        flight
    }

    /// Probes the vendor's default account and records the result. The login is `unknown` unless
    /// this probe learned it.
    pub(super) async fn probe(&self, vendor: &str) -> (CheckOutcome, LoginState) {
        let Some(adapter) = self.adapters.get(vendor) else { return (CheckOutcome::Failed, LoginState::Unknown) };
        let home = AccountHome::default();
        let probed = tokio::select! {
            () = self.stop.cancelled() => return (CheckOutcome::Failed, LoginState::Unknown),
            probed = tokio::time::timeout(CHECK_LIMIT, adapter.probe(&home)) => probed,
        };
        let code = match probed {
            Ok(Ok(probe)) => {
                self.registry.observe_login(vendor, "", probe.login);
                return (CheckOutcome::Ok, probe.login);
            }
            Ok(Err(error)) => error.code(),
            Err(_) => Code::DeadlineExceeded,
        };
        if code == Code::NotFound {
            self.registry.observe_cli_missing(vendor);
            return (CheckOutcome::NotInstalled, LoginState::Unknown);
        }
        let outcome = if code == Code::DeadlineExceeded { CheckOutcome::TimedOut } else { CheckOutcome::Failed };
        self.registry.observe_check_failed(vendor, outcome);
        self.logger.log(LogLevel::Warn, &format!("vendor check failed: {vendor}: {code}"));
        (outcome, LoginState::Unknown)
    }
}
